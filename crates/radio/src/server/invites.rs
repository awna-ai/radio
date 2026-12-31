//! Who is in a room of an internal or external network, or in one shared with a linked network.
//! Whoever comes in reads the room, and what they have read can't be taken back. So letting anybody in
//! is the person's own step (SECURITY N15): asked for over the socket, it is taken only once they confirm
//! it in Radio's own alert, one for everybody asked for at once. Taking somebody out needs no word.
use super::*;
use crate::confirm::Invitation;

/// The most computers one invitation names, so that the alert can name each of them.
const INVITED_MAX: usize = 20;
const INVITE_COUNT: &str = "an invitation names 1 to 20 computers";
const INVITE_ASKED: &str = "an invitation into that room already waits for confirmation";
const INVITE_MOVED: &str = "what you were asked about has changed; ask again";
const NO_MEMBERS: &str = "the network's members could not be read";

impl Server {
    /// Asks the person to let `computers` into a room homed here. Nobody is in when this answers, but for
    /// those who were already: with nobody new among them it asks nothing, and says who is in the room.
    pub(super) fn room_invite(
        &mut self,
        room: String,
        computer: Option<String>,
        computers: Option<Vec<String>>,
        networks: bool,
    ) -> Result<Response, String> {
        let network = self.network_with_participants(&room, networks, NO_INVITATIONS)?;
        let named = match (computer, computers) {
            (Some(one), None) => vec![one],
            (None, Some(several)) if (1..=INVITED_MAX).contains(&several.len()) => several,
            _ => return Err(INVITE_COUNT.into()),
        };
        let joining = self.joining(&room, &network, &named)?;
        if joining.is_empty() {
            let inside = self.stored_or_own(&room, &network)?;
            return Ok(self.people(&room, inside));
        }
        // The person confirms their write for those in the room when they were asked; the store
        // refuses the same way while a held write waits.
        if confirm::lock(&self.confirmations).writes_into(&room) {
            return Err(radio_rooms::ROOM_AWAITS_APPROVAL.into());
        }
        let ask = self.invite_ask(&room, &joining)?;
        let row = self.store.room(&room)?.ok_or("no such room")?;
        self.ask_confirmation(
            Step {
                // A room id holds no line break, so no other step is about this.
                about: format!("invite\n{room}"),
                ask,
                kind: StepKind::Invite(Invitation {
                    network,
                    home: row.home,
                    created: row.created,
                    room,
                    computers: joining,
                }),
            },
            INVITE_ASKED,
        )?;
        Ok(Response {
            confirming: Some(true),
            ..success()
        })
    }

    /// Lets in whom the person said yes to, checked again now: all of them or nobody, only into the very
    /// room they were asked about, and only while Radio would ask the same. A write of the person's that
    /// waits by now was asked for later and is shown after this, so they know who reads it.
    pub(super) fn confirmed_invite(
        &mut self,
        invitation: &Invitation,
        ask: &Ask,
    ) -> Result<Response, String> {
        let (room, network) = (invitation.room.as_str(), invitation.network.as_str());
        self.store
            .room(room)?
            .filter(|row| {
                (&row.network, &row.home, row.created)
                    == (&invitation.network, &invitation.home, invitation.created)
            })
            .ok_or("no such room")?;
        self.network_with_participants(room, true, NO_INVITATIONS)?;
        let joining = self.joining(room, network, &invitation.computers)?;
        if joining != invitation.computers || self.invite_ask(room, &joining)? != *ask {
            return Err(INVITE_MOVED.into());
        }
        let opener = self.linking_key(network)?.public().to_string();
        let inside = self
            .store
            .add_participants(room, network, &self.host, &opener, &joining)?;
        // The other network is to know who joined. The invitation stands without it: a later round
        // does the same.
        let shared = self
            .store
            .room(room)?
            .is_some_and(|row| row.shared_with.is_some());
        if shared && let Ok(sync) = self.network_sync() {
            sync.start_link_round();
        }
        Ok(self.people(room, inside))
    }

    /// Who is in a room that has participants, first to last, its home first: here, or where its home is,
    /// as far as that one has said.
    pub(super) fn room_participant_list(
        &mut self,
        room: &str,
        networks: bool,
    ) -> Result<Response, String> {
        if self.shared_computer()? {
            return Err(SHARED_NO_ROOMS.into());
        }
        self.require_room(room, networks)?;
        let row = self.store.room(room)?.ok_or("no such room")?;
        if !self.has_participants(&row)? {
            return Err(NO_PARTICIPANTS.into());
        }
        let inside = if self.store.is_cached(room)? {
            self.store.participants(room)?
        } else {
            self.stored_or_own(room, &row.network)?
        };
        Ok(self.people(room, inside))
    }

    /// Those in a room homed here. This computer alone, until somebody is let in and the store keeps both.
    fn stored_or_own(&mut self, room: &str, network: &str) -> Result<Vec<String>, String> {
        let stored = self.store.participants(room)?;
        if !stored.is_empty() {
            return Ok(stored);
        }
        Ok(vec![self.linking_key(network)?.public().to_string()])
    }

    pub(super) fn people(&mut self, room: &str, inside: Vec<String>) -> Response {
        Response {
            room_participants: self.room_participants(room, &inside),
            participants: Some(inside),
            ..success()
        }
    }

    /// Those of `computers` who aren't in the room yet, each once and in the order given, when every one of
    /// them may be in it: an accepted member of the room's network, or in a shared room of the linked one.
    fn joining(
        &mut self,
        room: &str,
        network: &str,
        computers: &[String],
    ) -> Result<Vec<String>, String> {
        let keys = computers
            .iter()
            .map(|computer| computer_id(computer))
            .collect::<Result<Vec<_>, _>>()?;
        let opener = self.linking_key(network)?.public();
        let shared_with = self.store.room(room)?.and_then(|row| row.shared_with);
        let mut joining: Vec<String> = vec![];
        let mut refused = None;
        for key in keys.iter().filter(|key| **key != opener) {
            // Every one is looked at, so that all the cards still missing are asked for at once.
            if let Err(error) = self.require_invitable(network, shared_with.as_deref(), key) {
                refused.get_or_insert(error);
            }
            let id = key.to_string();
            if !joining.contains(&id) {
                joining.push(id);
            }
        }
        refused.map_or_else(|| self.store.newcomers(room, &joining), Err)
    }

    fn require_invitable(
        &mut self,
        network: &str,
        shared_with: Option<&str>,
        key: &radio_link::EndpointId,
    ) -> Result<(), String> {
        let standing = self.linking_store(network)?.standing(key)?;
        if standing == radio_link::admit::Standing::Accepted {
            return Ok(());
        }
        // One that the room's own network removed comes in by no card of the other's.
        let other = shared_with
            .filter(|_| standing != radio_link::admit::Standing::Refused)
            .ok_or(NOT_NETWORK_MEMBER)?;
        self.require_linked_member(network, other, key)
    }

    /// What Radio asks before `joining` come into the room. Each has a line of its own: the names are other
    /// people's text, so they stand in quotes that they can't close, beside the fingerprint.
    fn invite_ask(&mut self, room: &str, joining: &[String]) -> Result<Ask, String> {
        let row = self.store.room(room)?.ok_or("no such room")?;
        let title = in_quotes(&row.title);
        let shared = row
            .shared_with
            .as_deref()
            .map(|other| format!(", shared with {}", self.short_network(other, row.belongs())))
            .unwrap_or_default();
        let mut lines = vec![
            format!(
                "Room: {title}, in {} ({}){shared}",
                self.short_network(&row.network, row.belongs()),
                self.scope_of(row.belongs())?
            ),
            String::new(),
        ];
        for one in self.invited_people(room, joining)? {
            lines.push(self.invited_line(&one, row.belongs())?);
        }
        lines.extend([
            String::new(),
            "They get the room's messages of the last 30 days, and everything after that.".into(),
            String::new(),
            format!("Room id: {room}"),
        ]);
        lines.extend(self.belongs_lines(row.belongs()));
        Ok(Ask {
            confirm_label: "Invite".into(),
            header: format!("Let {} into {title}?", counted(joining.len(), "computer")),
            message: lines.join("\n"),
        })
    }

    /// Who they are, compared with everybody in the room's network, or in a shared room in both: who is
    /// meant may be in neither the room nor the invitation.
    fn invited_people(
        &mut self,
        room: &str,
        joining: &[String],
    ) -> Result<Vec<radio_client::NetworkParticipant>, String> {
        let (_, members) = self.moderation_store(room)?.ok_or(NO_MEMBERS)?;
        let mut sides = self.sides(room)?;
        if let Some(sides) = &mut sides {
            sides.people.extend_from_slice(joining);
            sides.people.extend(name_ops::members(&members)?);
            if let Some(theirs) = &sides.theirs {
                sides.people.extend(name_ops::members(theirs)?);
            }
        }
        Ok(name_ops::named(&members, joining, sides.as_ref())?)
    }

    fn invited_line(
        &mut self,
        one: &radio_client::NetworkParticipant,
        belongs: Belongs,
    ) -> Result<String, String> {
        let who = &one.participant;
        let (called, word) = match &who.name {
            Some(name) if who.vouched_by.is_some() => (in_quotes(name), ", vouched for"),
            Some(name) => (in_quotes(name), ", nobody has vouched for this name"),
            // A computer of the person's signs no name for the others in the room.
            None => match self.own_computer(&one.computer)? {
                Some(name) => (format!("Your computer {}", in_quotes(&name)), ""),
                None => ("No name".into(), ""),
            },
        };
        let twin = if who.duplicate_name {
            ", and somebody else goes by it"
        } else {
            ""
        };
        let from = who
            .network
            .as_deref()
            .map(|network| format!(", from {}", self.short_network(network, belongs)))
            .unwrap_or_default();
        Ok(format!("{called}, {}{word}{twin}{from}", who.fingerprint))
    }

    /// What the person's own computer with this key is called; none for anybody else's.
    fn own_computer(&mut self, key: &str) -> Result<Option<String>, String> {
        let db = self.fleet_db()?;
        if db.personal_network()?.is_none() {
            return Ok(None);
        }
        Ok(db
            .computers()?
            .into_iter()
            .find(|computer| {
                computer.key == key && computer.state == radio_link::fleet_db::State::Accepted
            })
            .and_then(|computer| computer.name))
    }

    /// A network's name, or its id when that doesn't read cleanly. Where a room's two networks have one
    /// name, the start of the id tells them apart, as it does in the lines at the end.
    fn short_network(&mut self, network: &str, belongs: Belongs) -> String {
        let Some(name) = self.network_name(network) else {
            return network.to_owned();
        };
        let alike = belongs
            .shared_with
            .is_some_and(|other| self.network_name(other) == self.network_name(belongs.network));
        if alike {
            format!("{name} ({}…)", network.get(..8).unwrap_or(network))
        } else {
            name
        }
    }
}
