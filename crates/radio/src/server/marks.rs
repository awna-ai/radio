//! The person's marks on this computer: a network's scope, its working together and its direct
//! connection, and the relays they trust. Asked for over the socket, a mark changes only once the
//! person confirms it in Radio's own alert; with Radio stopped, `radio` asks at its command line.
//! `link_ops` has the mark of a linked network this computer isn't in.
//! Deleting what is left of a network (`left_networks`) drops marks for good, and is asked the same way.
//! So is how this computer stands in a network (`standing`): its name there, leaving, and deleting one it left.
//! So is what a founder signs for a link (`link_ops`), but only while Radio runs: signing needs its links.
use super::*;
use radio_link::fleet_db::Scope;

/// Refused over the socket: a shared computer has no one at it to answer an alert.
const SHARED_MARKS: &str = "a shared computer's marks change only at its own command line";
const SHARED_LEFT: &str = "a shared computer deletes that only at its own command line";
const MARK_ASKED: &str = "that change already waits for confirmation";
pub(super) const MARK_MOVED: &str = "the mark changed while you were asked; ask again";
const NOT_CHANGED: &str = "nothing was changed";
/// Refused at the command line: only a Radio that starts upgrades the stores an older one keeps.
const OLDER_STORES: &str =
    "Radio has not started since it was upgraded; start it once, then ask again";
/// What the alert adds when it asks for the scope of a first join.
const JUST_JOINED: &str = "\nThis computer just joined it. It stays external unless you change it.";
/// The most members an alert names; it counts the rest.
const NAMED_MAX: usize = 20;

/// A change to one mark, checked, with the question that asks for it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct MarkAsk {
    /// The mark itself, whatever its new value: one ask for it waits at a time.
    pub(super) about: String,
    pub(super) ask: Ask,
    /// The keys of the members an agreement to work together covers, as the question names them.
    pub(super) members: Option<Vec<String>>,
    /// What refuses the change when the question changed after it was asked.
    pub(super) moved: &'static str,
}

impl MarkAsk {
    /// Refuses when Radio would now say something the person was not shown. A line they were
    /// shown that no longer applies, such as what else a change turns off, refuses nothing.
    fn still(&self, ask: &Ask, members: Option<&[String]>) -> Result<(), String> {
        if self.members.as_deref() != members {
            return Err(radio_link::fleet_db::MEMBERS_CHANGED.into());
        }
        let shown = |line| ask.message.lines().any(|asked| asked == line);
        if self.ask.header != ask.header || !self.ask.message.lines().all(shown) {
            return Err(self.moved.into());
        }
        Ok(())
    }
}

/// Whether `request` changes a mark or how this computer stands in a network, or deletes what is left
/// of one: what the person can also say at the command line while Radio is stopped. Listing the relays
/// the person trusts changes none.
pub fn changes_mark(request: &Request) -> bool {
    match request {
        Request::NetworkScopeSet { .. }
        | Request::NetworkWorkTogetherSet { .. }
        | Request::NetworkDirectSet { .. }
        | Request::NetworkLinkMark { .. }
        | Request::NetworkLeftDelete { .. } => true,
        Request::NetworkRelayKnown { url, .. } => url.is_some(),
        _ => standing::changes_standing(request),
    }
}

/// Whether only the person's confirmation in Radio's own alert takes the step: a changed mark, how this
/// computer stands in a network, or a founder's side of a link. Declining one and ending it need none.
pub(super) fn asks_person(request: &Request) -> bool {
    changes_mark(request) || signs_link(request)
}

pub(super) fn signs_link(request: &Request) -> bool {
    matches!(
        request,
        Request::NetworkLinkRequest { .. } | Request::NetworkLinkAccept { .. }
    )
}

impl Server {
    /// Checks what can be checked with no change, then asks the person to confirm the step.
    pub(super) fn ask_mark(&mut self, request: Request) -> Result<Response, String> {
        let shared = if matches!(request, Request::NetworkLeftDelete { .. }) {
            SHARED_LEFT
        } else if standing::changes_standing(&request) {
            standing::SHARED_STANDING
        } else {
            SHARED_MARKS
        };
        let MarkAsk {
            about,
            ask,
            members,
            ..
        } = self.mark_ask(&request)?;
        if self.shared_computer()? {
            return Err(shared.into());
        }
        self.ask_confirmation(
            Step {
                about,
                kind: StepKind::Mark { request, members },
                ask,
            },
            MARK_ASKED,
        )?;
        Ok(Response {
            confirming: Some(true),
            ..success()
        })
    }

    /// Asks the person whether a network just joined, external until they say so, is internal. True when
    /// Radio's alert asks, for this join or still for an earlier one. Where it can't, they mark the network later, as any other.
    pub(super) fn ask_joined_scope(&mut self, network: &str) -> bool {
        let request = Request::NetworkScopeSet {
            network: network.into(),
            scope: Scope::Internal.as_str().into(),
        };
        let Ok(MarkAsk { about, mut ask, .. }) = self.mark_ask(&request) else {
            return false;
        };
        ask.message.push_str(JUST_JOINED);
        let kind = StepKind::Mark {
            request,
            members: None,
        };
        self.ask_confirmation(Step { about, kind, ask }, MARK_ASKED)
            .map_or_else(|refused| refused == MARK_ASKED, |()| true)
    }

    /// None for a network whose store can't be read, which never fails the ask.
    pub(super) fn founder_line(&self, network: &str) -> Option<String> {
        self.network_store_file(network).ok()?;
        let record = self.network_store(network).ok()?.fleet().ok()??;
        let founder = radio_link::participant::fingerprint(&record.body.founder);
        Some(format!("Its founder, by fingerprint: {founder}"))
    }

    /// A network's `scope` as a question shows it. One the person hasn't said is Radio's choice.
    pub(super) fn scope_now(&mut self, network: &str, scope: &str) -> Result<String, String> {
        Ok(if self.fleet_db()?.scope_unsaid(network)? {
            format!("{scope}, until you say which it is")
        } else {
            scope.into()
        })
    }

    /// Whether there is no index yet: then there is no network and no relay marked, and asking makes
    /// none.
    pub(super) fn no_index(&self) -> bool {
        self.fleet_db.is_none()
            && self.fleet_db_path.as_deref().is_some_and(|path| {
                fs::symlink_metadata(path)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            })
    }

    fn mark_ask(&mut self, request: &Request) -> Result<MarkAsk, String> {
        if let Request::NetworkLeftDelete { network } = request {
            return self.left_ask(network);
        }
        if signs_link(request) {
            return self.link_ask(request);
        }
        let no_index = self.no_index();
        if no_index && !matches!(request, Request::NetworkRelayKnown { .. }) {
            return Err("no such network".into());
        }
        if let Request::NetworkLinkMark {
            network,
            entry,
            scope,
        } = request
        {
            return self.link_mark_ask(network, entry, scope);
        }
        if standing::changes_standing(request) {
            return self.standing_ask(request);
        }
        let mut members = None;
        let (about, header, mut lines, now, new) = match request {
            Request::NetworkScopeSet { network, scope } => {
                let info = self.require_member_network(network)?;
                let scope = Scope::parse(scope)?;
                if scope == Scope::Personal {
                    return Err("a network's scope is internal or external".into());
                }
                if info.scope == "personal" {
                    return Err("the personal network's scope is fixed".into());
                }
                let mut new = scope.as_str().to_owned();
                if scope == Scope::External {
                    if self
                        .agreement(network)?
                        .is_some_and(|record| record.body.on)
                    {
                        new.push_str("\nThis also turns working together off.");
                    }
                    if info.direct_port.is_some() {
                        new.push_str("\nThis also turns the direct connection off.");
                    }
                }
                let mut lines = vec![self.network_line(network)];
                // Anyone can found another network under this id, and a rejoin may be of that one.
                lines.extend(self.founder_line(network));
                lines.push("Mark: scope".into());
                (
                    format!("scope {network}"),
                    "Change a network's scope?",
                    lines,
                    self.scope_now(network, &info.scope)?,
                    new,
                )
            }
            Request::NetworkWorkTogetherSet { network, on } => {
                self.app_network_member(network)?;
                let (db, _) = self.network_store_and_key(network)?;
                let keys = db.network_members()?;
                let now = match db.own_work_together()? {
                    Some(record) if record.body.on => {
                        if !on
                            || record.body.members == radio_link::work_together::members_hash(&keys)
                        {
                            "on"
                        } else {
                            "on, for an earlier list of members"
                        }
                    }
                    _ => "off",
                };
                let mut new = if *on { "on" } else { "off" }.to_owned();
                if *on {
                    new.push_str(&member_lines(&name_ops::named(&db, &keys, None)?));
                    members = Some(keys);
                }
                (
                    format!("work together {network}"),
                    "Change working together?",
                    vec![self.network_line(network), "Mark: working together".into()],
                    now.to_owned(),
                    new,
                )
            }
            Request::NetworkDirectSet { network, port } => {
                self.can_connect_directly(network, *port)?;
                let row = self.fleet_db()?.check_network_direct(network, *port)?;
                (
                    format!("direct {network}"),
                    "Change a network's connection?",
                    vec![self.network_line(network), "Mark: connection".into()],
                    connection(row.direct_port),
                    connection(*port),
                )
            }
            Request::NetworkRelayKnown {
                url: Some(url),
                known,
            } => {
                if !radio_link::code::relay_name(url) {
                    return Err("not a relay address".into());
                }
                let url = radio_link::relay_gate::canonical_relay(url);
                let marked = if no_index {
                    Vec::new()
                } else {
                    self.fleet_db()?.known_relays()?
                };
                let (now, new) = (marked.contains(&url), known.unwrap_or(true));
                if new && !now && marked.len() >= radio_link::fleet_db::KNOWN_RELAYS_MAX {
                    return Err(radio_link::fleet_db::KNOWN_RELAYS_FULL.into());
                }
                let word = |marked| if marked { "yes" } else { "no" }.to_owned();
                (
                    format!("relay {url}"),
                    "Change a relay you trust?",
                    vec![format!("Relay: {url}"), "Mark: a relay you trust".into()],
                    word(now),
                    word(new),
                )
            }
            _ => unreachable!("not a mark"),
        };
        lines.push(format!("Now: {now}"));
        lines.push(format!("New: {new}"));
        Ok(MarkAsk {
            about,
            ask: Ask {
                confirm_label: "Change".into(),
                header: header.into(),
                message: lines.join("\n"),
            },
            members,
            moved: MARK_MOVED,
        })
    }

    /// Refuses a direct connection this membership or this computer cannot have.
    fn can_connect_directly(&mut self, network: &str, port: Option<u16>) -> Result<(), String> {
        let info = self.require_member_network(network)?;
        if info.scope == "personal" {
            return Err(radio_link::fleet_db::PERSONAL_DIRECT.into());
        }
        if info.scope == "external" {
            return Err(radio_link::fleet_db::EXTERNAL_DIRECT.into());
        }
        if port.is_some() && self.fleet_db()?.link_addresses()?.is_empty() {
            return Err(radio_link::endpoint::NO_OWN_ADDRESS.into());
        }
        Ok(())
    }

    /// Changes a mark the person confirmed, when the question they answered still holds. An
    /// agreement to work together is signed only over the `members` the person was shown.
    pub(super) fn change_mark(
        &mut self,
        request: Request,
        ask: &Ask,
        members: Option<&[String]>,
        now: f64,
    ) -> Result<Response, String> {
        self.mark_ask(&request)?.still(ask, members)?;
        match request {
            Request::NetworkScopeSet { network, scope } => {
                self.require_member_network(&network)?;
                let scope = Scope::parse(&scope)?;
                // First: telling the others below can take minutes, and a mark that then fails
                // leaves writes held, never one let out.
                if scope == Scope::External {
                    self.store.hold_queued(&network, now)?;
                }
                if scope == Scope::External
                    && self
                        .agreement(&network)?
                        .is_some_and(|record| record.body.on)
                {
                    told(self.set_network_work_together(&network, false, now, None))?;
                }
                let row = self.fleet_db()?.set_network_scope(&network, scope)?;
                Ok(Response {
                    network: Some(self.network_info(row)),
                    ..success()
                })
            }
            Request::NetworkWorkTogetherSet { network, on } => {
                self.app_network_member(&network)?;
                let delivered = told(self.set_network_work_together(&network, on, now, members))?;
                Ok(Response {
                    network: Some(self.require_network(&network)?),
                    delivered: delivered.map(|count| count as u64),
                    ..success()
                })
            }
            Request::NetworkDirectSet { network, port } => {
                self.can_connect_directly(&network, port)?;
                let row = self.fleet_db()?.set_network_direct(&network, port)?;
                Ok(Response {
                    network: Some(self.network_info(row)),
                    ..success()
                })
            }
            Request::NetworkRelayKnown { url, known } => self.network_relay_known(url, known, now),
            Request::NetworkLeftDelete { network } => self.delete_left(&network),
            Request::NetworkNameSet { network, name } => {
                self.network_name_set(&network, &name, now)
            }
            Request::NetworkLeave { ref network } | Request::NetworkForget { ref network } => {
                let network = network.clone();
                self.take_leave(&network, request, now)
            }
            Request::NetworkLinkMark {
                network,
                entry,
                scope,
            } => self.link_mark(&network, &entry, &scope),
            Request::NetworkLinkRequest { network, other } => {
                self.network_link_request(&network, &other, ask)
            }
            Request::NetworkLinkAccept {
                network,
                computer,
                entry,
            } => self.network_link_accept(&network, &computer, &entry),
            _ => unreachable!("not a mark"),
        }
    }

    /// This computer's newest signed choice on working together; none without its store.
    fn agreement(
        &self,
        network: &str,
    ) -> Result<Option<radio_link::work_together::WorkTogetherRecord>, String> {
        if self.network_store_file(network).is_err() {
            return Ok(None);
        }
        Ok(self.network_store(network)?.own_work_together()?)
    }
}

/// A choice still being sent is already signed and stored, and no one waits for this answer to
/// ask again: the person's mark is made, with no count of the members told.
pub(super) fn told(delivered: Result<usize, String>) -> Result<Option<usize>, String> {
    match delivered {
        Err(error) if error == radio_link::node::STILL_TELLING => Ok(None),
        delivered => delivered.map(Some),
    }
}

/// The alert's line for a direct connection's port.
fn connection(port: Option<u16>) -> String {
    port.map_or_else(
        || "relays only".into(),
        |port| format!("direct on port {port}"),
    )
}

/// The members an agreement covers, one on each line: this computer, then the others by fingerprint
/// and the name each signed for itself. A name holds no line break, so none can pass for two members.
pub(super) fn member_lines(members: &[radio_client::NetworkParticipant]) -> String {
    let mut lines = vec![
        "\nMembers, by fingerprint and the name each gives itself:".to_owned(),
        "this computer".to_owned(),
    ];
    let others = members.iter().filter(|member| !member.own);
    lines.extend(others.take(NAMED_MAX - 1).map(|member| {
        let name = member.participant.name.as_deref().unwrap_or("(no name)");
        radio_rooms::clean_status_line(&format!("{} {name}", member.participant.fingerprint))
    }));
    let named = lines.len() - 1;
    if members.len() > named {
        lines.push(format!("and {} more", members.len() - named));
    }
    lines.join("\n")
}

/// Where a stopped Radio's stores and lock are.
pub struct Stopped {
    pub socket: PathBuf,
    pub rooms_db: PathBuf,
    pub link_dir: PathBuf,
    pub fleet_db: PathBuf,
}

impl Stopped {
    /// This computer's stores under Radio's own lock, serving nothing and starting no link.
    pub(super) fn open(&self) -> Result<Server, String> {
        let lock = serve_lock(&self.socket)?;
        // Asking must not upgrade these two stores: the Radio that keeps them would then refuse to start.
        if radio_rooms::store_is_older(&self.rooms_db)?
            || (self.fleet_db.exists() && radio_link::fleet_db::store_is_older(&self.fleet_db)?)
        {
            return Err(OLDER_STORES.into());
        }
        let store = RoomStore::open(&self.rooms_db)?;
        Ok(
            Server::new(None, lock, store, &self.rooms_db, String::new())
                .with_link_dir(self.link_dir.clone())
                .with_fleet_db(self.fleet_db.clone()),
        )
    }

    /// Changes a mark with Radio stopped, once `confirm` says yes to the question it is shown.
    /// Radio's lock is held while the mark is read and while it is written, never while the
    /// person is asked, so a command left waiting cannot keep Radio from starting.
    pub fn change_mark(
        &self,
        request: Request,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<Response, String> {
        // A computer Radio never ran on has nothing to mark; no store is made for it.
        if !self.rooms_db.is_file() {
            return Err(radio_client::NOT_RUNNING.into());
        }
        let named = |error: String| network_phrase(&error).to_owned();
        let mut server = self.open()?;
        if let Request::NetworkLeave { network } = &request
            && server.is_personal(network)?
        {
            // Its other computers are told, which only a running Radio does.
            return Err(radio_client::NOT_RUNNING.into());
        }
        let asked = server.mark_ask(&request).map_err(named)?;
        drop(server);
        if !confirm(&format!("{}\n\n{}", asked.ask.header, asked.ask.message)) {
            return Err(NOT_CHANGED.into());
        }
        self.open()?
            .change_mark(request, &asked.ask, asked.members.as_deref(), now()?)
            .map_err(named)
    }
}
