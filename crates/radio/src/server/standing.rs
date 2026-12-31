//! How this computer stands in a network: the name it shows there, leaving it, and deleting what stays
//! of one it left. The person's own steps, asked for as a mark is (`marks`): over the socket none is
//! taken before they confirm it in Radio's own alert, and with Radio stopped `radio` asks at its command line.
//! Leaving a personal network differs in one way: the other computers have to be told, which only a
//! running Radio does. So where no alert can ask, it goes when asked: it only takes away.
use super::marks::MarkAsk;
use super::*;

/// Refused over the socket: a shared computer has no one at it to answer an alert.
pub(super) const SHARED_STANDING: &str =
    "a shared computer changes that only at its own command line";
const PERSONAL_STAYS: &str = "the personal network is never forgotten; leave it instead";
const STANDING_MOVED: &str = "what you were asked about has changed; ask again";

pub(super) fn changes_standing(request: &Request) -> bool {
    matches!(
        request,
        Request::NetworkNameSet { .. }
            | Request::NetworkLeave { .. }
            | Request::NetworkForget { .. }
    )
}

impl Server {
    /// Whether a question of Radio's can reach the person on this computer.
    fn can_ask(&mut self) -> Result<bool, String> {
        Ok(self.confirm.is_some() && !self.shared_computer()?)
    }

    /// Whether `request` leaves a personal network where no alert can ask.
    pub(super) fn leaves_unasked(&mut self, request: &Request) -> Result<bool, String> {
        let Request::NetworkLeave { network } = request else {
            return Ok(false);
        };
        Ok(self.is_personal(network)? && !self.can_ask()?)
    }

    /// Whether `network` is a personal network this computer is in: its first, or a shared
    /// computer's later one.
    pub(super) fn is_personal(&mut self, network: &str) -> Result<bool, String> {
        if self.no_index() {
            return Ok(false);
        }
        let db = self.fleet_db()?;
        Ok(db
            .personal_network()?
            .is_some_and(|personal| personal.id == network)
            || db.later_personals()?.iter().any(|row| row.id == network))
    }

    /// `leave`, which names no network: the person is asked as `network_leave` asks them.
    pub(super) fn leave_fleet(&mut self, now: f64) -> Result<Response, String> {
        if !self.can_ask()? {
            return self.fleet_request(Request::Leave {}, now, false);
        }
        self.start_link()?;
        let network = self
            .fleet_db()?
            .personal_network()?
            .ok_or("not in a fleet")?
            .id;
        self.ask_mark(Request::NetworkLeave { network })
    }

    /// The question for one of the three, once all that would refuse it now is checked.
    pub(super) fn standing_ask(&mut self, request: &Request) -> Result<MarkAsk, String> {
        self.prune_removed_later()?;
        let (about, confirm_label, header, lines) = match request {
            Request::NetworkNameSet { network, name } => (
                format!("name {network}"),
                "Change",
                "Change this computer's name in a network?",
                self.name_lines(network, name)?,
            ),
            Request::NetworkLeave { network } if self.is_personal(network)? => {
                if self.require_personal_network(network).is_ok() {
                    self.start_link()?;
                }
                (
                    format!("leave {network}"),
                    "Leave",
                    "Leave your personal network?",
                    vec![
                        self.network_line(network),
                        "Your other computers in it are told, and this one forgets them.".into(),
                        "To come back, this computer needs a new code from one of them.".into(),
                    ],
                )
            }
            Request::NetworkLeave { network } => (
                format!("leave {network}"),
                "Leave",
                "Leave a network?",
                self.leave_lines(network)?,
            ),
            Request::NetworkForget { network } => (
                format!("forget {network}"),
                "Delete",
                "Delete a network this computer left?",
                self.forget_lines(network)?,
            ),
            _ => unreachable!("not how this computer stands in a network"),
        };
        Ok(MarkAsk {
            about,
            ask: Ask {
                confirm_label: confirm_label.into(),
                header: header.into(),
                message: lines.join("\n"),
            },
            members: None,
            moved: STANDING_MOVED,
        })
    }

    /// The network, and its founder: anyone can found another one under the same id.
    fn standing_lines(&mut self, network: &str) -> Vec<String> {
        let mut lines = vec![self.network_line(network)];
        lines.extend(self.founder_line(network));
        lines
    }

    fn name_lines(&mut self, network: &str, name: &str) -> Result<Vec<String>, String> {
        let info = self.require_member_network(network)?;
        if info.scope == "personal" {
            return Err(name_ops::PERSONAL.into());
        }
        // As it is signed. It holds no line break and nothing that isn't drawn.
        let name = radio_link::participant::clean_name(name)?;
        let (db, key) = self.network_store_and_key(network)?;
        let now = db
            .participant_name(&key.public().to_string())?
            .map_or_else(|| "no name".into(), |record| record.body.name);
        let mut lines = self.standing_lines(network);
        lines.extend([
            format!("Scope: {}", self.scope_now(network, &info.scope)?),
            format!("Now: {now}"),
            format!("New: {name}"),
            "Everyone in that network is sent it. A name can be changed, never taken away.".into(),
        ]);
        Ok(lines)
    }

    fn leave_lines(&mut self, network: &str) -> Result<Vec<String>, String> {
        let info = self.require_unleft_network(network)?;
        drop(self.relay_guard(network, false)?);
        let mut lines = self.standing_lines(network);
        lines.push("Its rooms stay on this computer, read only.".into());
        lines.push("To come back, this computer needs a new code.".into());
        if info.state == "member" {
            lines.push(
                "Radio doesn't tell the others, so this computer stays in their lists.".into(),
            );
            if self.founded(network) {
                lines.push(
                    "This computer founded it. Once it leaves, nobody can change its relays or who lets \
                     people in, or link it with another network. A linked network's founder can still end \
                     that link."
                        .into(),
                );
            }
        }
        Ok(lines)
    }

    /// Whether this computer is the founder of `network`; false for one whose store can't be read.
    fn founded(&self, network: &str) -> bool {
        self.network_store(network).is_ok_and(|db| {
            let own = db.own_network_key().ok().flatten();
            let record = db.fleet().ok().flatten();
            own.is_some() && record.map(|record| record.body.founder) == own
        })
    }

    fn forget_lines(&mut self, network: &str) -> Result<Vec<String>, String> {
        let info = self.require_forgettable(network)?;
        drop(self.relay_guard(network, false)?);
        let rooms = self
            .store
            .rooms_by_network()?
            .into_iter()
            .find_map(|(id, rooms)| (id == network).then_some(rooms))
            .unwrap_or_default();
        let mut lines = self.standing_lines(network);
        lines.push("This computer's keys there go too.".into());
        if self.recovery_file_here(network) {
            lines.push(
                "The network's recovery key is still in a file here, and that file goes too. Put the key in a \
                 password manager first."
                    .into(),
            );
        }
        if info.scope == "external" && !self.fleet_db()?.scope_unsaid(network)? {
            lines.push("It stays marked external, should this computer join it again.".into());
        }
        let held = self.store.held_list(Some(network))?.len();
        if held > 0 {
            lines.push(format!(
                "Drafts that wait for your review, deleted too: {held}"
            ));
        }
        // Last, since the titles are other people's text and a long alert may be cut.
        lines.extend(self.rooms_to_delete(network, rooms)?);
        Ok(lines)
    }

    /// Whether a founder's recovery key still waits here to be moved.
    fn recovery_file_here(&self, network: &str) -> bool {
        self.link_dir.as_deref().is_some_and(|dir| {
            fs::symlink_metadata(
                dir.join(radio_link::key::NETWORKS_DIR)
                    .join(format!("{network}.recovery.key")),
            )
            .is_ok()
        })
    }

    /// The left network that `network_forget` may delete.
    pub(super) fn require_forgettable(
        &mut self,
        network: &str,
    ) -> Result<radio_client::NetworkInfo, String> {
        radio_link::fleet_db::network_store_path(Path::new(""), network)
            .map_err(|_| "not a network")?;
        if self.is_personal(network)? {
            return Err(PERSONAL_STAYS.into());
        }
        let info = self.require_network(network)?;
        if info.scope == "personal" {
            return Err(PERSONAL_STAYS.into());
        }
        if info.state != "left" {
            return Err("leave the network first".into());
        }
        Ok(info)
    }

    /// Leaves or forgets a network, and stops its link, once the person said so or needn't.
    pub(super) fn take_leave(
        &mut self,
        network: &str,
        request: Request,
        now: f64,
    ) -> Result<Response, String> {
        let response = self.network_request(request, now)?;
        if response.ok {
            self.network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .stop_one(network, &self.log);
        }
        Ok(response)
    }
}
