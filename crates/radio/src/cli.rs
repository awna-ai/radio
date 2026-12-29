use radio_client::{Member, ModerationAct, REQUEST_MAX_BYTES, Request, Response};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
    path::PathBuf,
};

/// Said on stderr when one of the person's own steps waits for the person's confirmation in
/// Radio's own alert.
pub const CONFIRMING: &str = "waiting for your confirmation on this computer";

/// Where a post body or app section will be read after argument parsing.
#[derive(Debug, PartialEq)]
pub enum BodySource {
    Text(String),
    File(PathBuf),
}

/// One socket operation, with any body input still unresolved.
#[derive(Debug, PartialEq)]
pub struct Command {
    pub request: Request,
    pub body: Option<BodySource>,
}

fn member(value: &str) -> Result<Member, ()> {
    let (kind, name) = value.split_once(':').ok_or(())?;
    if !radio_rooms::is_kind(kind) || name.is_empty() {
        return Err(());
    }
    Ok(Member {
        kind: kind.into(),
        name: name.into(),
    })
}

fn digits<T: std::str::FromStr>(value: &str) -> Result<T, ()> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(());
    }
    value.parse().map_err(|_| ())
}

/// How many words follow `network moderate`, by the act that comes first.
fn moderation_words(words: &[&str]) -> Result<usize, ()> {
    match words.first() {
        Some(&"remove") => Ok(3),
        Some(&("hide" | "mute")) => Ok(4),
        _ => Err(()),
    }
}

fn moderation_act(words: &[&str]) -> Result<ModerationAct, ()> {
    match *words {
        ["remove", _, computer] => Ok(ModerationAct::Remove {
            computer: computer.into(),
        }),
        ["hide", _, room, seq] => Ok(ModerationAct::Hide {
            room: room.into(),
            seq: digits(seq)?,
        }),
        ["mute", _, room, computer] => Ok(ModerationAct::Mute {
            room: room.into(),
            computer: computer.into(),
        }),
        _ => Err(()),
    }
}

/// Parses one operation without reading files or stdin; file paths use the current directory.
#[allow(clippy::result_unit_err)]
pub fn parse(args: &[String]) -> Result<Command, ()> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    let mut relay_unmark = false;
    let mut shared = false;
    let (op, positional_count, rest, allowed): (&str, usize, &[&str], &[&str]) = match words
        .as_slice()
    {
        ["deliberation", "convene", rest @ ..] => (
            "deliberation_convene",
            1,
            rest,
            &["--title", "--as", "--kind", "--n", "--seat", "--time-box"],
        ),
        ["deliberation", "turn", rest @ ..] => (
            "deliberation_turn",
            1,
            rest,
            &["--as", "--body", "--body-file"],
        ),
        ["deliberation", "state", rest @ ..] => ("deliberation_state", 1, rest, &[]),
        ["deliberation", "time-box", rest @ ..] => {
            ("deliberation_time_box", 1, rest, &["--as", "--time-box"])
        }
        ["deliberation", "step", rest @ ..] => ("deliberation_step", 1, rest, &["--as"]),
        ["deliberation", "result", rest @ ..] => ("deliberation_result", 1, rest, &[]),
        ["message", rest @ ..] => ("message", 1, rest, &["--app"]),
        ["keep", rest @ ..] => {
            let computers = rest.iter().take_while(|word| !word.starts_with("--"));
            ("keep", computers.count(), rest, &["--app"])
        }
        ["kept", rest @ ..] => ("kept", 0, rest, &["--app"]),
        ["send", rest @ ..] => ("send", 2, rest, &["--app", "--name"]),
        ["delivery", "folder", "set", rest @ ..] => (
            "delivery_folder_set",
            1,
            rest,
            &["--app", "--personal-only"],
        ),
        ["delivery", "folder", "clear", rest @ ..] => {
            ("delivery_folder_clear", 0, rest, &["--app"])
        }
        ["deliveries", rest @ ..] => ("deliveries", 0, rest, &["--app", "--after", "--limit"]),
        ["network", "list", rest @ ..] => ("network_list", 0, rest, &[]),
        ["network", "direct", rest @ ..] => ("network_direct_set", 2, rest, &[]),
        ["network", "work-together", rest @ ..] => ("network_work_together_set", 2, rest, &[]),
        ["network", "scope", rest @ ..] => ("network_scope_set", 2, rest, &[]),
        ["outbox", "list", rest @ ..] => ("outbox_list", 0, rest, &["--network"]),
        ["outbox", "approve", rest @ ..] => (
            "outbox_approve",
            1,
            rest,
            &["--body", "--leak-check", "--as"],
        ),
        ["outbox", "decline", rest @ ..] => ("outbox_decline", 1, rest, &[]),
        ["about", rest @ ..] => ("about", 0, rest, &[]),
        ["log", rest @ ..] => ("log_read", 0, rest, &["--after", "--limit"]),
        ["network", "init", rest @ ..] => ("network_init", 1, rest, &["--scope"]),
        ["network", "join", rest @ ..] => {
            let (alone, rest) = match rest {
                ["--shared", rest @ ..] | [rest @ .., "--shared"] => (true, rest),
                _ => (false, rest),
            };
            shared = alone;
            let flags: &[&str] = if shared {
                &["--port", "--name"]
            } else {
                &["--name"]
            };
            ("network_join", 0, rest, flags)
        }
        ["network", "leave", rest @ ..] => ("network_leave", 1, rest, &[]),
        ["network", "forget", rest @ ..] => ("network_forget", 1, rest, &[]),
        ["network", "left", "list", rest @ ..] => {
            ("network_left_list", 0, rest, &["--after", "--limit"])
        }
        ["network", "left", "delete", rest @ ..] => ("network_left_delete", 1, rest, &[]),
        ["network", "link", "request", rest @ ..] => ("network_link_request", 2, rest, &[]),
        ["network", "link", "accept", rest @ ..] => ("network_link_accept", 3, rest, &[]),
        ["network", "link", "decline", rest @ ..] => ("network_link_decline", 3, rest, &[]),
        ["network", "link", "unlink", rest @ ..] => ("network_link_unlink", 2, rest, &[]),
        ["network", "link", "list", rest @ ..] => ("network_link_list", 1, rest, &[]),
        ["network", "link", "mark", rest @ ..] => ("network_link_mark", 3, rest, &[]),
        ["network", "code", "create", rest @ ..] => (
            "network_code_create",
            1,
            rest,
            &["--name", "--ttl", "--uses"],
        ),
        ["network", "code", "list", rest @ ..] => ("network_code_list", 1, rest, &[]),
        ["network", "code", "revoke", rest @ ..] => ("network_code_revoke", 2, rest, &[]),
        ["network", "admitter", "add", rest @ ..] => ("network_admitter_add", 2, rest, &[]),
        ["network", "admitter", "remove", rest @ ..] => ("network_admitter_remove", 2, rest, &[]),
        ["network", "moderator", "add", rest @ ..] => ("network_moderator_add", 2, rest, &[]),
        ["network", "moderator", "remove", rest @ ..] => ("network_moderator_remove", 2, rest, &[]),
        ["network", "moderate", "undo", rest @ ..] => {
            ("network_moderate_undo", moderation_words(rest)?, rest, &[])
        }
        ["network", "moderate", rest @ ..] => {
            ("network_moderate", moderation_words(rest)?, rest, &[])
        }
        ["network", "participant", "block", rest @ ..] => {
            ("network_participant_block", 2, rest, &[])
        }
        ["network", "participant", "unblock", rest @ ..] => {
            ("network_participant_unblock", 2, rest, &[])
        }
        ["network", "participant", "blocked", rest @ ..] => {
            ("network_participant_blocked", 1, rest, &[])
        }
        ["network", "participant", "list", rest @ ..] => {
            ("network_participant_list", 1, rest, &["--after", "--limit"])
        }
        ["network", "participant", "vouch", rest @ ..] => ("network_vouch", 3, rest, &[]),
        ["network", "participant", "unvouch", rest @ ..] => ("network_vouch_remove", 2, rest, &[]),
        ["network", "name", rest @ ..] => ("network_name_set", 2, rest, &[]),
        ["network", "relay", "add", rest @ ..] => ("network_relay_add", 2, rest, &["--weight"]),
        ["network", "relay", "weight", rest @ ..] => ("network_relay_weight", 3, rest, &[]),
        ["network", "relay", "remove", rest @ ..] => ("network_relay_remove", 2, rest, &[]),
        ["network", "relay", "list", rest @ ..] => ("network_relay_list", 1, rest, &[]),
        ["network", "rate", rest @ ..] if matches!(rest.len(), 1 | 3) => {
            ("network_rate", rest.len(), rest, &[])
        }
        ["network", "relay", "known", rest @ ..] => {
            let urls = match rest {
                [] => rest,
                [url] if !url.starts_with("--") => rest,
                [url, "--unmark"] if !url.starts_with("--") => {
                    relay_unmark = true;
                    &rest[..1]
                }
                _ => return Err(()),
            };
            ("network_relay_known", urls.len(), urls, &[])
        }
        ["network", "computer", "list", rest @ ..] => ("network_computer_list", 1, rest, &[]),
        ["network", "computer", "accept", rest @ ..] => ("network_computer_accept", 2, rest, &[]),
        ["network", "computer", "block", rest @ ..] => ("network_computer_block", 2, rest, &[]),
        ["network", "computer", "trust", rest @ ..] => ("network_computer_trust", 2, rest, &[]),
        ["network", "computer", "remove", rest @ ..] => ("network_computer_remove", 2, rest, &[]),
        ["hello", rest @ ..] => ("hello", 0, rest, &[]),
        ["join", rest @ ..] => ("join", 0, rest, &[]),
        ["leave", rest @ ..] => ("leave", 0, rest, &[]),
        ["computer", "remove", rest @ ..] => ("computer_remove", 1, rest, &[]),
        ["id", rest @ ..] => ("id", 0, rest, &[]),
        ["fleet", "init", rest @ ..] => ("fleet_init", 1, rest, &[]),
        ["code", "create", rest @ ..] => ("code_create", 0, rest, &["--name", "--ttl"]),
        ["code", "list", rest @ ..] => ("code_list", 0, rest, &[]),
        ["code", "revoke", rest @ ..] => ("code_revoke", 1, rest, &[]),
        ["resign", rest @ ..] => (
            "resign",
            0,
            rest,
            &["--app", "--section", "--section-file", "--roles"],
        ),
        ["computer", "records", rest @ ..] => (
            "computer_records",
            0,
            rest,
            &["--app", "--after", "--limit"],
        ),
        ["computer", "list", rest @ ..] => ("computer_list", 0, rest, &[]),
        ["computer", "accept", rest @ ..] => ("computer_accept", 1, rest, &[]),
        ["computer", "block", rest @ ..] => ("computer_block", 1, rest, &[]),
        ["computer", "trust", rest @ ..] => ("computer_trust", 1, rest, &[]),
        ["link", "address", "add", rest @ ..] => ("link_address_add", 1, rest, &[]),
        ["link", "address", "list", rest @ ..] => ("link_address_list", 0, rest, &[]),
        ["link", "address", "remove", rest @ ..] => ("link_address_remove", 1, rest, &[]),
        ["register", rest @ ..] => ("register", 0, rest, &["--app", "--app-version", "--member"]),
        ["room", "create", rest @ ..] => ("create", 1, rest, &["--title"]),
        ["rooms", rest @ ..] => ("rooms", 0, rest, &["--after", "--limit"]),
        ["post", rest @ ..] => ("post", 1, rest, &["--as", "--body", "--body-file"]),
        ["read", rest @ ..] => ("read", 1, rest, &["--as", "--since", "--limit"]),
        ["quote", rest @ ..] => (
            "quote",
            2,
            rest,
            &[
                "--as",
                "--messages",
                "--result",
                "--note",
                "--assistants-may-read",
            ],
        ),
        ["line", "list", rest @ ..] => ("list", 1, rest, &[]),
        ["line", "set", rest @ ..] => ("set", 3, rest, &["--as", "--expires-at"]),
        ["line", "clear", rest @ ..] => ("clear", 2, rest, &["--as"]),
        _ => return Err(()),
    };
    if rest.len() < positional_count {
        return Err(());
    }
    let (positionals, flags) = rest.split_at(positional_count);
    if positionals.iter().any(|value| allowed.contains(value)) {
        return Err(());
    }
    let (pairs, remainder) = flags.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(());
    }
    let mut seen = std::collections::HashMap::new();
    let mut members = Vec::new();
    for [flag, value] in pairs {
        if !allowed.contains(flag) {
            return Err(());
        }
        if *flag == "--member" || *flag == "--seat" {
            members.push(member(value)?);
        } else if seen.insert(*flag, *value).is_some() {
            return Err(());
        }
    }
    let required = |flag| seen.get(flag).copied().ok_or(());
    let author = || member(required("--as")?);
    let limit = || seen.get("--limit").map(|value| digits(value)).transpose();
    let on = |flag| match seen.get(flag) {
        None | Some(&"off") => Ok(false),
        Some(&"on") => Ok(true),
        Some(_) => Err(()),
    };
    let mut body = None;
    let request = match op {
        "deliberation_convene" => Request::DeliberationConvene {
            network: None,
            room: positionals[0].into(),
            title: required("--title")?.into(),
            author: author()?,
            kind: required("--kind")?.into(),
            n: seen.get("--n").map(|value| digits(value)).transpose()?,
            seats: members,
            time_box: seen.get("--time-box").map(|value| (*value).into()),
            drafted_from: None,
            leak_check: None,
            shared_with: None,
        },
        "deliberation_turn" => {
            body = Some(match (seen.get("--body"), seen.get("--body-file")) {
                (Some(text), None) => BodySource::Text((*text).into()),
                (None, Some(path)) => BodySource::File((*path).into()),
                _ => return Err(()),
            });
            Request::DeliberationTurn {
                networks: false,
                room: positionals[0].into(),
                author: author()?,
                body: String::new(),
                drafted_from: None,
                leak_check: None,
            }
        }
        "deliberation_state" => Request::DeliberationState {
            networks: false,
            room: positionals[0].into(),
        },
        "deliberation_time_box" => Request::DeliberationTimeBox {
            networks: false,
            room: positionals[0].into(),
            author: author()?,
            time_box: required("--time-box")?.into(),
        },
        "deliberation_step" => Request::DeliberationStep {
            networks: false,
            room: positionals[0].into(),
            author: author()?,
        },
        "deliberation_result" => Request::DeliberationResult {
            networks: false,
            room: positionals[0].into(),
        },
        "message" => {
            body = Some(BodySource::File("-".into()));
            Request::Message {
                network: None,
                app: required("--app")?.into(),
                computer: positionals[0].into(),
                body: String::new(),
            }
        }
        "keep" => Request::Keep {
            network: None,
            app: required("--app")?.into(),
            computers: positionals.iter().map(|&name| name.into()).collect(),
        },
        "kept" => Request::Kept {
            network: None,
            app: required("--app")?.into(),
        },
        "send" => {
            let path = std::path::Path::new(positionals[1]);
            let last = path.file_name().and_then(|name| name.to_str()).ok_or(())?;
            let file = std::path::absolute(path).map_err(|_| ())?;
            Request::Send {
                network: None,
                app: required("--app")?.into(),
                computer: positionals[0].into(),
                name: seen.get("--name").copied().unwrap_or(last).into(),
                file: file.into_os_string().into_string().map_err(|_| ())?,
            }
        }
        "delivery_folder_set" => Request::DeliveryFolderSet {
            app: required("--app")?.into(),
            folder: std::path::absolute(positionals[0])
                .map_err(|_| ())?
                .into_os_string()
                .into_string()
                .map_err(|_| ())?,
            personal_only: match seen.get("--personal-only").copied() {
                None => None,
                Some("on") => Some(true),
                Some("off") => Some(false),
                Some(_) => return Err(()),
            },
        },
        "delivery_folder_clear" => Request::DeliveryFolderClear {
            app: required("--app")?.into(),
        },
        "deliveries" => Request::Deliveries {
            app: required("--app")?.into(),
            after: seen.get("--after").map(|value| digits(value)).transpose()?,
            limit: limit()?,
        },
        "network_list" => Request::NetworkList {},
        "network_direct_set" => Request::NetworkDirectSet {
            network: positionals[0].into(),
            port: match positionals[1] {
                "off" => None,
                value => {
                    let port = digits::<u16>(value)?;
                    if port == 0 {
                        return Err(());
                    }
                    Some(port)
                }
            },
        },
        "network_work_together_set" => Request::NetworkWorkTogetherSet {
            network: positionals[0].into(),
            on: match positionals[1] {
                "on" => true,
                "off" => false,
                _ => return Err(()),
            },
        },
        "outbox_list" => Request::OutboxList {
            network: seen.get("--network").map(|value| (*value).into()),
        },
        "outbox_approve" => Request::OutboxApprove {
            id: positionals[0].into(),
            body: seen.get("--body").map(|value| (*value).into()),
            leak_check: seen.get("--leak-check").map(|value| (*value).into()),
            as_member: seen.get("--as").map(|value| member(value)).transpose()?,
        },
        "outbox_decline" => Request::OutboxDecline {
            id: positionals[0].into(),
        },
        "about" => Request::About {},
        "log_read" => Request::LogRead {
            after: seen
                .get("--after")
                .map(|value| digits::<u64>(value))
                .transpose()?,
            limit: seen
                .get("--limit")
                .map(|value| digits::<u32>(value))
                .transpose()?,
        },
        "network_scope_set" => Request::NetworkScopeSet {
            network: positionals[0].into(),
            scope: positionals[1].into(),
        },
        "network_init" => Request::NetworkInit {
            name: positionals[0].into(),
            scope: seen.get("--scope").map(|value| (*value).into()),
        },
        "network_code_create" => Request::NetworkCodeCreate {
            uses: seen
                .get("--uses")
                .map(|value| digits::<u32>(value))
                .transpose()?,
            network: positionals[0].into(),
            name: seen.get("--name").map(|value| (*value).into()),
            ttl: seen
                .get("--ttl")
                .map(|value| digits(value).or_else(|()| lifetime(value)))
                .transpose()?,
        },
        "network_code_list" => Request::NetworkCodeList {
            network: positionals[0].into(),
        },
        "network_code_revoke" => Request::NetworkCodeRevoke {
            network: positionals[0].into(),
            id: positionals[1].into(),
        },
        "network_admitter_add" => Request::NetworkAdmitterAdd {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_admitter_remove" => Request::NetworkAdmitterRemove {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_moderator_add" => Request::NetworkModeratorAdd {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_moderator_remove" => Request::NetworkModeratorRemove {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_moderate" => Request::NetworkModerate {
            network: positionals[1].into(),
            act: moderation_act(positionals)?,
        },
        "network_moderate_undo" => Request::NetworkModerateUndo {
            network: positionals[1].into(),
            act: moderation_act(positionals)?,
        },
        // One op, three commands: which one it was decides what is asked.
        "network_participant_block" | "network_participant_unblock" => {
            Request::NetworkParticipantBlock {
                network: positionals[0].into(),
                computer: Some(positionals[1].into()),
                on: Some(op == "network_participant_block"),
            }
        }
        "network_participant_blocked" => Request::NetworkParticipantBlock {
            network: positionals[0].into(),
            computer: None,
            on: None,
        },
        "network_participant_list" => Request::NetworkParticipantList {
            network: positionals[0].into(),
            after: seen.get("--after").map(|value| (*value).into()),
            limit: limit()?,
        },
        "network_vouch" => Request::NetworkVouch {
            network: positionals[0].into(),
            computer: positionals[1].into(),
            name: positionals[2].into(),
        },
        "network_vouch_remove" => Request::NetworkVouchRemove {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_name_set" => Request::NetworkNameSet {
            network: positionals[0].into(),
            name: positionals[1].into(),
        },
        "network_relay_add" => {
            body = Some(BodySource::File("-".into()));
            Request::NetworkRelayAdd {
                network: positionals[0].into(),
                url: positionals[1].into(),
                token: String::new().into(),
                weight: seen
                    .get("--weight")
                    .map(|value| digits(value))
                    .transpose()?,
            }
        }
        "network_relay_weight" => Request::NetworkRelayWeight {
            network: positionals[0].into(),
            url: positionals[1].into(),
            weight: digits(positionals[2])?,
        },
        "network_relay_remove" => Request::NetworkRelayRemove {
            network: positionals[0].into(),
            url: positionals[1].into(),
        },
        "network_rate" => Request::NetworkRate {
            network: positionals[0].into(),
            minute: positionals.get(1).map(|value| digits(value)).transpose()?,
            day: positionals.get(2).map(|value| digits(value)).transpose()?,
        },
        "network_relay_known" => Request::NetworkRelayKnown {
            url: positionals.first().map(|url| (*url).into()),
            known: relay_unmark.then_some(false),
        },
        "network_relay_list" => Request::NetworkRelayList {
            network: positionals[0].into(),
        },
        "network_join" => {
            body = Some(BodySource::File("-".into()));
            Request::NetworkJoin {
                shared,
                code: String::new(),
                port: seen.get("--port").map(|value| digits(value)).transpose()?,
                name: seen.get("--name").map(|name| (*name).into()),
            }
        }
        "network_left_list" => Request::NetworkLeftList {
            after: seen.get("--after").map(|value| (*value).into()),
            limit: limit()?,
        },
        "network_left_delete" => Request::NetworkLeftDelete {
            network: positionals[0].into(),
        },
        "network_link_request" => Request::NetworkLinkRequest {
            network: positionals[0].into(),
            other: positionals[1].into(),
        },
        "network_link_accept" => Request::NetworkLinkAccept {
            network: positionals[0].into(),
            computer: positionals[1].into(),
            entry: positionals[2].into(),
        },
        "network_link_decline" => Request::NetworkLinkDecline {
            network: positionals[0].into(),
            computer: positionals[1].into(),
            entry: positionals[2].into(),
        },
        "network_link_unlink" => Request::NetworkLinkUnlink {
            network: positionals[0].into(),
            entry: positionals[1].into(),
        },
        "network_link_list" => Request::NetworkLinkList {
            network: positionals[0].into(),
        },
        "network_link_mark" => Request::NetworkLinkMark {
            network: positionals[0].into(),
            entry: positionals[1].into(),
            scope: positionals[2].into(),
        },
        "network_forget" => Request::NetworkForget {
            network: positionals[0].into(),
        },
        "network_leave" => Request::NetworkLeave {
            network: positionals[0].into(),
        },
        "network_computer_list" => Request::NetworkComputerList {
            network: positionals[0].into(),
        },
        "network_computer_accept" => Request::NetworkComputerAccept {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_computer_block" => Request::NetworkComputerBlock {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_computer_trust" => Request::NetworkComputerTrust {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "network_computer_remove" => Request::NetworkComputerRemove {
            network: positionals[0].into(),
            computer: positionals[1].into(),
        },
        "hello" => Request::Hello {},
        "id" => Request::Id {},
        "join" => {
            body = Some(BodySource::File("-".into()));
            Request::Join {
                code: String::new(),
            }
        }
        "leave" => Request::Leave {},
        "computer_remove" => Request::ComputerRemove {
            computer: positionals[0].into(),
        },
        "fleet_init" => Request::FleetInit {
            name: positionals[0].into(),
        },
        "code_create" => Request::CodeCreate {
            name: seen.get("--name").map(|value| (*value).into()),
            ttl: seen.get("--ttl").map(|value| lifetime(value)).transpose()?,
        },
        "code_list" => Request::CodeList {},
        "code_revoke" => Request::CodeRevoke {
            id: positionals[0].into(),
        },
        "resign" => {
            body = match (seen.get("--section"), seen.get("--section-file")) {
                (Some(text), None) => Some(BodySource::Text((*text).into())),
                (None, Some(path)) => Some(BodySource::File((*path).into())),
                (None, None) => None,
                _ => return Err(()),
            };
            Request::Resign {
                app: required("--app")?.into(),
                section: None,
                roles: seen.get("--roles").map(|names| {
                    if names.is_empty() {
                        Vec::new()
                    } else {
                        names.split(',').map(String::from).collect()
                    }
                }),
            }
        }
        "computer_records" => Request::ComputerRecords {
            app: required("--app")?.into(),
            after: seen.get("--after").map(|value| (*value).into()),
            limit: limit()?,
        },
        "computer_list" => Request::ComputerList {},
        "computer_accept" => Request::ComputerAccept {
            computer: positionals[0].into(),
        },
        "computer_block" => Request::ComputerBlock {
            computer: positionals[0].into(),
        },
        "computer_trust" => Request::ComputerTrust {
            computer: positionals[0].into(),
        },
        "link_address_add" => Request::LinkAddressAdd {
            address: positionals[0].into(),
        },
        "link_address_list" => Request::LinkAddressList {},
        "link_address_remove" => Request::LinkAddressRemove {
            address: positionals[0].into(),
        },
        "register" => Request::Register {
            app: required("--app")?.into(),
            app_version: required("--app-version")?.into(),
            members: members.into_iter().map(Into::into).collect(),
        },
        "create" => Request::CreateRoom {
            network: None,
            room: positionals[0].into(),
            title: required("--title")?.into(),
            author: None,
            drafted_from: None,
            leak_check: None,
            shared_with: None,
        },
        "rooms" => Request::ListRooms {
            networks: false,
            after: seen.get("--after").map(|value| (*value).into()),
            limit: limit()?,
        },
        "post" => {
            body = Some(match (seen.get("--body"), seen.get("--body-file")) {
                (Some(text), None) => BodySource::Text((*text).into()),
                (None, Some(path)) => BodySource::File((*path).into()),
                _ => return Err(()),
            });
            Request::Post {
                network: None,
                networks: false,
                room: positionals[0].into(),
                author: author()?,
                body: String::new(),
                drafted_from: None,
                leak_check: None,
            }
        }
        "read" => Request::Read {
            networks: false,
            room: positionals[0].into(),
            since: seen.get("--since").map(|value| digits(value)).transpose()?,
            limit: limit()?,
            reader: seen.get("--as").map(|_| author()).transpose()?,
        },
        "quote" => Request::QuotePost {
            from: positionals[0].into(),
            from_network: None,
            messages: seen
                .get("--messages")
                .map(|list| list.split(',').map(digits).collect::<Result<_, _>>())
                .transpose()?,
            room: positionals[1].into(),
            network: None,
            author: author()?,
            note: seen.get("--note").map(|note| (*note).into()),
            result: on("--result")?,
            assistants_may_read: on("--assistants-may-read")?,
        },
        "list" => Request::Status {
            networks: false,
            room: positionals[0].into(),
        },
        "set" => {
            let expires_at = seen
                .get("--expires-at")
                .map(|value| {
                    value.parse::<f64>().map_err(|_| ()).and_then(|value| {
                        if value.is_finite() {
                            Ok(value)
                        } else {
                            Err(())
                        }
                    })
                })
                .transpose()?;
            Request::StatusSet {
                network: None,
                networks: false,
                room: positionals[0].into(),
                key: positionals[1].into(),
                line: positionals[2].into(),
                author: author()?,
                expires_at,
                drafted_from: None,
                leak_check: None,
            }
        }
        "clear" => Request::StatusClear {
            network: None,
            networks: false,
            room: positionals[0].into(),
            key: positionals[1].into(),
            author: author()?,
        },
        _ => unreachable!(),
    };
    Ok(Command { request, body })
}

fn lifetime(value: &str) -> Result<u64, ()> {
    let (number, multiplier) = if let Some(number) = value.strip_suffix('m') {
        (number, 60)
    } else if let Some(number) = value.strip_suffix('h') {
        (number, 3600)
    } else {
        return Err(());
    };
    digits::<u64>(number)?.checked_mul(multiplier).ok_or(())
}

fn read_body(reader: impl Read, maximum: usize) -> Result<String, (i32, String)> {
    let mut bytes = Vec::new();
    reader
        .take((maximum + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| (2, "radio: the body file could not be read".into()))?;
    if bytes.len() > maximum {
        return Err(if maximum == 8192 {
            (2, "radio: the message is larger than 8 KiB".into())
        } else {
            (1, format!("radio: {}", radio_rooms::MESSAGE_INVALID))
        });
    }
    String::from_utf8(bytes).map_err(|_| (2, "radio: the body is not UTF-8".into()))
}

impl Command {
    /// Resolves a post body or app section with a bounded read before the socket or HOME is consulted.
    pub fn resolve(mut self, stdin: impl Read) -> Result<Request, (i32, String)> {
        if let Some(source) = self.body {
            let maximum = if matches!(self.request, Request::Message { .. }) {
                8192
            } else {
                REQUEST_MAX_BYTES
            };
            let section_file = matches!(self.request, Request::Resign { .. })
                && matches!(source, BodySource::File(_));
            let body = match source {
                BodySource::Text(text) => text,
                BodySource::File(path) if path.as_os_str() == "-" => read_body(stdin, maximum)?,
                BodySource::File(path) => read_body(
                    File::open(path)
                        .map_err(|_| (2, "radio: the body file could not be read".into()))?,
                    maximum,
                )?,
            };
            if section_file && body.is_empty() {
                return Err((2, "radio: the section file is empty".into()));
            }
            if body.len() > REQUEST_MAX_BYTES {
                return Err((1, format!("radio: {}", radio_rooms::MESSAGE_INVALID)));
            }
            match &mut self.request {
                Request::Post {
                    body: destination, ..
                }
                | Request::Message {
                    body: destination, ..
                }
                | Request::DeliberationTurn {
                    body: destination, ..
                } => *destination = body,
                Request::Resign { section, .. } => *section = Some(body),
                Request::NetworkRelayAdd { token, .. } => {
                    let value = body.trim();
                    if value.is_empty() || value.contains(['\r', '\n']) {
                        return Err((
                            2,
                            "radio: read one relay token line on standard input".into(),
                        ));
                    }
                    *token = value.to_owned().into();
                }
                Request::Join { code } | Request::NetworkJoin { code, .. } => {
                    let body = body
                        .strip_suffix("\r\n")
                        .or_else(|| body.strip_suffix('\n'))
                        .unwrap_or(&body);
                    if body.is_empty() {
                        return Err((2, "radio: no join code on standard input".into()));
                    }
                    *code = body.into();
                }
                _ => {}
            }
        }
        Ok(self.request)
    }
}

/// Shows `question` on `stderr` and reads one line; only `yes` confirms.
pub fn confirm_here(question: &str, stderr: &mut impl Write, stdin: impl BufRead) -> bool {
    const CAP: u64 = 16;
    let shown = writeln!(
        stderr,
        "Radio is stopped, so this changes its stores here.\n\n{question}\n"
    )
    .and_then(|()| write!(stderr, "Type yes to make this change: "))
    .and_then(|()| stderr.flush());
    let mut line = String::new();
    // A line that fills the cap may go on past it, so it is no answer.
    shown.is_ok()
        && stdin.take(CAP).read_line(&mut line).is_ok()
        && (line.len() as u64) < CAP
        && line.trim() == "yes"
}

/// Prints Radio's answer line unchanged on `stdout`, and [`CONFIRMING`] on `stderr` when the
/// answer waits for the person's confirmation; only the answer line's write can fail.
pub fn write_answer(
    stdout: &mut impl Write,
    stderr: &mut impl Write,
    response: &Response,
    line: &str,
) -> io::Result<()> {
    writeln!(stdout, "{line}")?;
    stdout.flush()?;
    if response.confirming == Some(true) {
        let _ = writeln!(stderr, "{CONFIRMING}");
    }
    Ok(())
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
