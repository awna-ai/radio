//! Links between networks, over the socket. What a founder signs, and which ask or record counts, is
//! the network store's to say; whether a link counts on this computer is up to its own marks of the
//! two networks, read here each time: its mark of one it is in, and for one it isn't in the mark
//! the person made for it (`network_link_mark`). What passes between two networks this computer is in, in the
//! background, is here too. A shared computer passes nothing from one network to another (N8).
use super::marks::{MARK_MOVED, MarkAsk};
use super::*;
use network_links::{NetworkLinks, NetworkSync, start_network_push};
use radio_client::{NetworkLink, NetworkLinkAsk};
use radio_link::{
    admit::Standing,
    fleet::{FleetBody, FleetRecord},
    fleet_db::{FleetDb, LinkedNetwork, Network, Scope, network_store_path},
    link_ask::LinkAsk,
    member_card::CARDS_MAX,
    node::Linking,
};
use std::collections::{BTreeMap, BTreeSet};

const SHARED: &str = "a shared computer never links networks";
const NO_MARK: &str = "this computer isn't in that network, so it has no mark for it";
const OTHER_SCOPE: &str = "an internal and an external network never link";
const UNSAID: &str = "say whether the network this computer joined is internal or external first";
const LINKED: &str = "those networks are linked already";
const NOT_ASKED: &str = "that network didn't ask to link";
const NOT_LINKED: &str = "the network isn't linked with that one, and hasn't asked it";
const NO_RECORD: &str = "this computer has no record of that network under that founder";
const NOTHING_LINKED: &str = "those two networks aren't linked";
const NOT_THAT_RECORD: &str = "the link is not with that network as this computer knows it";
const LOCAL_ROOM: &str = "a room of this computer alone is shared with no network";
const HERE_ALREADY: &str = "that is this computer, which is in the room already";
const CARD_ASKED: &str = "the linked network was asked to show that the computer is its member; invite it again in a minute";
const NO_CARD: &str = "that computer is not a member of the network, and no card shows it is one of the linked network";
const FOUNDER_ONLY: &str = "only the network's founder links it with another";
const LINK_MOVED: &str = "the networks changed while you were asked; ask again";
/// How often the background round runs when nothing starts it sooner.
pub(super) const LINK_ROUND: Duration = Duration::from_secs(600);

/// Why a link doesn't count on this computer, or an ask can't be agreed to here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WhyNot {
    Shared,
    NotAgreed,
    NoMark,
    /// This computer joined one of them, and the person hasn't said its scope.
    Unsaid,
    OtherScope,
}

impl WhyNot {
    fn word(self) -> String {
        match self {
            Self::Shared => "shared",
            Self::NotAgreed => "not_agreed",
            Self::NoMark | Self::Unsaid => "no_mark",
            Self::OtherScope => "other_scope",
        }
        .into()
    }

    fn refusal(self) -> &'static str {
        match self {
            Self::Shared => SHARED,
            Self::NotAgreed => NOT_LINKED,
            Self::NoMark => NO_MARK,
            Self::Unsaid => UNSAID,
            Self::OtherScope => OTHER_SCOPE,
        }
    }
}

/// An ask this computer made since Radio started, by its signature: another one in its place starts
/// again. `delivered` is what the other founder's computer answered, none until it does.
pub(super) struct Handing {
    signature: String,
    pub(super) delivered: Option<bool>,
}

/// What a founder's computer signs a side of a link with: its own store and key, what it signs for, and
/// the guard that keeps any other record from being signed meanwhile.
struct ToSign<T> {
    db: FleetDb,
    key: radio_link::SecretKey,
    with: T,
    _guard: relay_ops::RelayGuard,
}

/// The networks of an ask: the one that asks, then the one it asks.
pub(super) type Pair = (String, String);

/// This computer's own marks, as the index and each network's store hold them.
pub(super) struct Marks<'a> {
    pub(super) index: &'a FleetDb,
    pub(super) index_path: &'a Path,
}

impl Marks<'_> {
    /// This computer's own store of a network it is a member of now, to read, with its mark. The personal
    /// one counts as internal.
    fn member(&self, id: &str) -> Result<Option<(Scope, FleetDb)>, &'static str> {
        let rows = self.index.networks()?;
        let row = rows.iter().find(|row| row.id == id);
        let Some(row) = row.filter(|row| row.state == "member") else {
            return Ok(None);
        };
        let db = open_read(self.index_path, row)?;
        let scope = match row.scope {
            Scope::Personal => Scope::Internal,
            scope => scope,
        };
        Ok((!db.removed_here()?).then_some((scope, db)))
    }

    fn store(&self, id: &str) -> Result<FleetDb, &'static str> {
        open(self.index_path, &self.index.network(id)?)
    }

    /// Why `network` and the network that `entry` is for don't link here, by this computer's marks.
    /// The other one's id is anyone's to write into a record, so it counts as a network this computer
    /// is in only under the founder this computer knows it by.
    fn why_not(
        &self,
        network: &str,
        other: &str,
        entry: &str,
    ) -> Result<Option<WhyNot>, &'static str> {
        if self.index.shared_computer()? {
            return Ok(Some(WhyNot::Shared));
        }
        let Some((own, _)) = self.member(network)? else {
            return Ok(Some(WhyNot::NoMark));
        };
        let theirs = self.of(other, entry)?;
        // Of one this computer left, the person's mark from outside is the only one.
        if self.index.scope_unsaid(network)?
            || self.member(other)?.is_some() && self.index.scope_unsaid(other)?
        {
            return Ok(Some(WhyNot::Unsaid));
        }
        Ok(match theirs {
            None => Some(WhyNot::NoMark),
            Some(theirs) if own != theirs => Some(WhyNot::OtherScope),
            Some(_) => None,
        })
    }

    /// This computer's mark of the network that `entry` is for: its own when it is in one with the id
    /// `other`, else the one the person made for that very entry.
    fn of(&self, other: &str, entry: &str) -> Result<Option<Scope>, &'static str> {
        let Some((scope, db)) = self.member(other)? else {
            return self.index.link_mark(other, entry);
        };
        let known = db.fleet()?.is_some_and(|it| it.body.link_entry() == entry);
        Ok(known.then_some(scope))
    }

    /// `why_not` for an ask this computer made: only a member of the other network can, so once it
    /// left, no mark of that one brings the ask back.
    fn why_not_ask(
        &self,
        network: &str,
        other: &str,
        entry: &str,
    ) -> Result<Option<WhyNot>, &'static str> {
        let why = self.why_not(network, other, entry)?;
        Ok(match why {
            None if self.member(other)?.is_none() => Some(WhyNot::NoMark),
            why => why,
        })
    }

    /// Whether both sides say that `link`, one of `network`'s, stands, and why it doesn't count on this
    /// computer. `own` is `network`'s own entry. Why it doesn't is an error where that can't be read:
    /// most callers take that as [`shown`] does, for a link that counts for nothing.
    fn standing(
        &self,
        network: &str,
        own: Option<&str>,
        link: &LinkedNetwork,
    ) -> Result<(bool, Result<Option<WhyNot>, &'static str>), &'static str> {
        let body = link.record.as_ref().map(|record| &record.body);
        let ended = match (body, own) {
            (Some(body), Some(own)) if link.agreed => self.ended(body, own),
            _ => Ok(true),
        };
        let agreed = !matches!(ended, Ok(true));
        let why = match (body, ended) {
            _ if self.index.shared_computer()? => Ok(Some(WhyNot::Shared)),
            (Some(body), Ok(false)) => self.why_not(network, &body.id, &link.entry),
            // It may have ended, whatever a second look would find.
            (Some(_), Err(error)) => Err(error),
            _ => Ok(Some(WhyNot::NotAgreed)),
        };
        Ok((agreed, why))
    }

    /// The entry of the link between `network`, whose store `db` is, and `other` while it counts on this
    /// computer; else why it doesn't.
    fn counting(
        &self,
        network: &str,
        db: &FleetDb,
        other: &str,
    ) -> Result<Result<String, WhyNot>, &'static str> {
        let own = db.fleet()?.map(|record| record.body.link_entry());
        let mut reason = WhyNot::NotAgreed;
        for link in db.linked_networks()? {
            let record = link.record.as_ref();
            if record.is_none_or(|record| record.body.id != other) {
                continue;
            }
            let (_, why) = self.standing(network, own.as_deref(), &link)?;
            match shown(why) {
                None => return Ok(Ok(link.entry)),
                Some(why) => reason = why,
            }
        }
        Ok(Err(reason))
    }

    /// The entry of the link between `network` and `other` while it counts on this computer.
    pub(super) fn entry(&self, network: &str, other: &str) -> Result<Option<String>, &'static str> {
        Ok(match self.member(network)? {
            Some((_, db)) => self.counting(network, &db, other)?.ok(),
            None => None,
        })
    }

    /// Whether the link between `network` and `other` counts on this computer, or an error where a store
    /// or a mark that would say so can't be read.
    pub(super) fn counts(&self, network: &str, other: &str) -> Result<bool, &'static str> {
        let Some((_, db)) = self.member(network)? else {
            return Ok(false);
        };
        let own = db.fleet()?.map(|record| record.body.link_entry());
        for link in db.linked_networks()? {
            let record = link.record.as_ref();
            if record.is_some_and(|record| record.body.id == other)
                && self.standing(network, own.as_deref(), &link)?.1?.is_none()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// This computer's own store of a network it is a member of now.
    pub(super) fn own_store(&self, id: &str) -> Result<Option<FleetDb>, &'static str> {
        Ok(self.member(id)?.map(|(_, db)| db))
    }

    /// The ids of the networks whose link with `network` counts on this computer.
    pub(super) fn all_counting(&self, network: &str) -> Result<Vec<String>, &'static str> {
        let Some((_, db)) = self.member(network)? else {
            return Ok(vec![]);
        };
        let own = db.fleet()?.map(|record| record.body.link_entry());
        let mut others = vec![];
        for link in db.linked_networks()? {
            if shown(self.standing(network, own.as_deref(), &link)?.1).is_none() {
                others.extend(link.record.map(|record| record.body.id));
            }
        }
        Ok(others)
    }

    /// `why_not` for a list. A network whose store can't be read has no mark to go by: it counts for
    /// nothing, and hides none of the others.
    fn shown_why(&self, network: &str, other: &str, entry: &str) -> Option<WhyNot> {
        shown(self.why_not(network, other, entry))
    }

    /// Whether this computer's own store of a linked network says that the link with the one under
    /// `own` has ended. The copy beside the link, `held`, may be a round behind it, or ahead of it.
    pub(super) fn ended(&self, held: &FleetBody, own: &str) -> Result<bool, &'static str> {
        let Some((_, db)) = self.member(&held.id)? else {
            return Ok(false);
        };
        Ok(db.fleet()?.is_some_and(|it| {
            it.body.link_entry() == held.link_entry()
                && it.body.version > held.version
                && !it.body.links.iter().any(|link| link == own)
        }))
    }
}

fn shown(why: Result<Option<WhyNot>, &'static str>) -> Option<WhyNot> {
    why.unwrap_or(Some(WhyNot::NoMark))
}

/// The store of a network in the index at `index_path`, which is the personal network's own.
fn open(index_path: &Path, row: &Network) -> Result<FleetDb, &'static str> {
    open_store(&store_path(index_path, row)?)
}

/// [`open`] for reads alone, which never waits for whoever writes there.
fn open_read(index_path: &Path, row: &Network) -> Result<FleetDb, &'static str> {
    let path = store_path(index_path, row)?;
    FleetDb::open_reader(&path).or_else(|_| open_store(&path))
}

fn store_path(index_path: &Path, row: &Network) -> Result<PathBuf, &'static str> {
    if row.scope == Scope::Personal {
        Ok(index_path.to_owned())
    } else {
        network_store_path(index_path, &row.id)
    }
}

/// The key this computer has in a network: in the personal one its own.
fn own_key(link_dir: &Path, row: &Network) -> Result<radio_link::SecretKey, &'static str> {
    if row.scope == Scope::Personal {
        radio_link::key::load_or_create(link_dir)
    } else {
        radio_link::key::load_network_key(link_dir, &row.id)
    }
}

impl Server {
    /// What a founder needs to ask `other` to link with `id`, with every check of the ask made.
    fn link_to_ask(&mut self, id: &str, other: &str) -> Result<ToSign<FleetRecord>, String> {
        let (db, key) = self.linking_founder(id)?;
        let theirs = self.linking_store(other)?.fleet()?;
        let theirs = theirs.ok_or("no such network")?;
        let entry = theirs.body.link_entry();
        self.require_same_mark(id, other, &entry)?;
        let guard = self.relay_guard(id, false)?;
        let linked = db.linked_networks()?;
        if linked.iter().any(|link| link.agreed && link.entry == entry) {
            return Err(LINKED.into());
        }
        db.check_ask_to_link(&key, &theirs)?;
        Ok(ToSign {
            db,
            key,
            with: theirs,
            _guard: guard,
        })
    }

    /// What a founder needs to agree to the ask that `computer` made with `entry`, with every check
    /// of the answer made.
    fn link_to_accept(
        &mut self,
        id: &str,
        computer: &str,
        entry: &str,
    ) -> Result<ToSign<LinkAsk>, String> {
        let (db, key) = self.linking_founder(id)?;
        let ask = waiting(&db, computer, entry)?;
        self.require_same_mark(id, &ask.body.record.body.id, entry)?;
        let guard = self.relay_guard(id, false)?;
        db.check_agree_to_link(&key, &ask)?;
        Ok(ToSign {
            db,
            key,
            with: ask,
            _guard: guard,
        })
    }

    /// The question before a founder's computer signs for a link: an ask to `other`, or the yes to one.
    /// What it names of the other network is in the record its founder signed.
    pub(super) fn link_ask(&mut self, request: &Request) -> Result<MarkAsk, String> {
        let (id, other, does) = match request {
            Request::NetworkLinkRequest { network, other } => {
                let theirs = self.link_to_ask(network, other)?.with.body;
                (
                    network,
                    theirs,
                    "Your network asks that one's founder to link the two. They are linked once its \
                     founder has said yes."
                        .to_owned(),
                )
            }
            Request::NetworkLinkAccept {
                network,
                computer,
                entry,
            } => {
                let ask = self.link_to_accept(network, computer, entry)?.with.body;
                let does = format!(
                    "It asked to link, from the computer {}. Your yes links the two.",
                    radio_link::participant::fingerprint(&ask.from)
                );
                (network, ask.record.body, does)
            }
            _ => unreachable!("not a link to sign"),
        };
        let mut lines = vec![self.network_line(id), self.own_mark_line(id)?];
        lines.extend(other_lines(&other));
        lines.extend([
            does,
            "The members of each are then shown the other's name, founder and relays, and its admitters, \
             moderators and links as codes that name no one. A computer in both can open rooms the two \
             share."
                .into(),
        ]);
        if self.fleet_db()?.network(id)?.scope == Scope::Personal {
            lines.push(
                "Whoever is in such a room sees each computer of yours that is in it.".into(),
            );
        }
        Ok(MarkAsk {
            about: format!("link {id} {}", other.id),
            ask: Ask {
                confirm_label: "Link".into(),
                header: "Link your network with another?".into(),
                message: lines.join("\n"),
            },
            members: None,
            moved: LINK_MOVED,
        })
    }

    /// Asks once the person confirmed `asked` (`link_ask`), and only for the entry it showed them: the
    /// other network's record can change right up to here.
    pub(super) fn network_link_request(
        &mut self,
        id: &str,
        other: &str,
        asked: &Ask,
    ) -> Result<Response, String> {
        let ToSign {
            mut db,
            key,
            with: theirs,
            _guard,
        } = self.link_to_ask(id, other)?;
        let line = link_line(&theirs.body);
        if !asked.message.lines().any(|shown| shown == line) {
            return Err(LINK_MOVED.into());
        }
        let member = self.linking_key(other)?.public();
        let before = db.fleet()?.map(|record| record.body.version);
        let ask = db.ask_to_link(&key, &member, &theirs)?;
        drop(db);
        let sync = self.network_sync()?;
        // A founder that a recovery named signs a first record of its own with the ask.
        if before != Some(ask.body.record.body.version) {
            start_network_push(&sync, id, &ask.body.record);
        }
        links(&sync).handing.insert(
            (id.into(), other.into()),
            Handing {
                signature: ask.signature,
                delivered: None,
            },
        );
        sync.start_link_round();
        self.links_answer(id)
    }

    /// Agrees once the person confirmed it (`link_ask`).
    pub(super) fn network_link_accept(
        &mut self,
        id: &str,
        computer: &str,
        entry: &str,
    ) -> Result<Response, String> {
        let ToSign {
            mut db,
            key,
            with: ask,
            _guard,
        } = self.link_to_accept(id, computer, entry)?;
        let other = ask.body.record.body.id;
        let mut own = db.open_link_asks()?.into_iter();
        let own = own.find(|(network, _)| *network == other);
        let record = db.agree_to_link(&key, computer, entry)?;
        drop(db);
        // An ask of this network's to the same one is closed with it, so it goes there too.
        if let Some((_, ask)) = own {
            let sync = self.network_sync()?;
            links(&sync).handing.remove(&(id.into(), other.clone()));
            sync.take_back(id, &other, &ask);
        }
        self.link_signed(id, &record)?;
        self.links_answer(id)
    }

    pub(super) fn network_link_decline(
        &mut self,
        id: &str,
        computer: &str,
        entry: &str,
    ) -> Result<Response, String> {
        let (mut db, key) = self.linking_founder(id)?;
        let other = waiting(&db, computer, entry)?.body.record.body.id;
        db.decline_link_ask(&key, computer, &other)?;
        drop(db);
        self.links_answer(id)
    }

    /// Ends this network's side of a link, takes back an ask to the same network, or both.
    pub(super) fn network_link_unlink(
        &mut self,
        id: &str,
        entry: &str,
    ) -> Result<Response, String> {
        let (mut db, key) = self.linking_founder(id)?;
        // Before anything is read: the background round may be signing this very link.
        let _guard = self.relay_guard(id, false)?;
        let linked = db.linked_networks()?;
        let linked = linked.into_iter().find(|link| link.entry == entry);
        let signed = linked.is_some();
        // The ask may be to a newer founder than the link is for.
        let network = linked.and_then(|link| Some(link.record?.body.id));
        let mut asks = db.open_link_asks()?.into_iter();
        let asked =
            asks.find(|(other, ask)| ask.body.to == entry || Some(other) == network.as_ref());
        if !signed && asked.is_none() {
            return Err(NOT_LINKED.into());
        }
        // The ask is closed here first: from then on an answer to it links nothing.
        if let Some((other, _)) = &asked {
            db.close_link_ask(&key, other)?;
        }
        if signed {
            let record = db.unlink_network(&key, entry)?;
            self.link_signed(id, &record)?;
        }
        drop(db);
        if let Some((other, ask)) = asked {
            let sync = self.network_sync()?;
            links(&sync).handing.remove(&(id.into(), other.clone()));
            // A shared computer tells the other network nothing (N8).
            if !self.shared_computer()? {
                sync.take_back(id, &other, &ask);
            }
        }
        self.links_answer(id)
    }

    pub(super) fn network_link_list(&mut self, id: &str) -> Result<Response, String> {
        self.require_member_network(id)?;
        self.links_answer(id)
    }

    /// The question that asks for a mark of a network this computer isn't in, one that `id` links with
    /// or that asked it to. What it names comes from that network's own record, as its founder signed it.
    pub(super) fn link_mark_ask(
        &mut self,
        id: &str,
        entry: &str,
        scope: &str,
    ) -> Result<MarkAsk, String> {
        let store = self.linking_store(id)?;
        let scope = Scope::parse(scope)?;
        if self.shared_computer()? {
            return Err(SHARED.into());
        }
        let other = linked_or_asking(&store, entry)?;
        let asks = store.link_asks()?.into_iter();
        let mut asks = asks.map(|ask| ask.body.record.body);
        let asked = asks.any(|body| body.link_entry() == entry);
        // By the newest founder known of it, as the store refuses a second link: a link whose founder
        // was replaced gives way to the new one's.
        let links_otherwise = store.linked_networks()?.iter().any(|link| {
            let record = link.record.as_ref();
            record.is_some_and(|it| it.body.id == other.id && it.body.link_entry() != entry)
        });
        let index = self.fleet_db()?;
        let now = index.check_link_mark(&other.id, entry, scope)?;
        let rows = index.networks()?;
        let personal = scope == Scope::Internal
            && rows
                .iter()
                .any(|row| row.scope == Scope::Personal && row.state == "member");
        let row = rows.iter().find(|row| row.id == other.id);
        let was_external = match row {
            Some(row) => row.scope == Scope::External && !index.scope_unsaid(&other.id)?,
            None => index.was_external(&other.id)?,
        };
        drop(index);
        // As for a join: they may be a personal network's, left with no keys to know it by.
        if row.is_none() {
            self.check_unknown_rooms(&other.id)?;
        }
        let now = match now {
            None => "no mark".into(),
            Some((of, now)) if of == entry => now.as_str().into(),
            Some((of, now)) => format!(
                "no mark for this link. Your mark of that network for the link {of}, {}, ends",
                now.as_str()
            ),
        };
        let mut lines = vec![self.network_line(id), self.own_mark_line(id)?];
        lines.extend(other_lines(&other));
        lines.extend([
            "Mark: the other network, which this computer isn't in".into(),
            format!("Now: {now}"),
            format!("New: {}", scope.as_str()),
            format!(
                "Its links then count on this computer with networks you mark {}{}, and with no others.",
                scope.as_str(),
                if personal {
                    " and with your personal network"
                } else {
                    ""
                }
            ),
        ]);
        if was_external {
            lines.push("It was marked external while this computer was in it.".into());
        }
        if links_otherwise {
            lines.push(
                "Your network links with that id under another founder or recovery key already, and \
                 can't link with both."
                    .into(),
            );
        }
        if asked {
            lines.push(
                "It asked to link. Your network can agree only while both marks are the same."
                    .into(),
            );
        }
        Ok(MarkAsk {
            about: format!("link mark {}", other.id),
            ask: Ask {
                confirm_label: "Change".into(),
                header: "Change your mark of another network?".into(),
                message: lines.join("\n"),
            },
            members: None,
            moved: MARK_MOVED,
        })
    }

    /// This computer's own mark of the network `id`, in a question about a link.
    fn own_mark_line(&mut self, id: &str) -> Result<String, String> {
        let scope = self.fleet_db()?.network(id)?.scope;
        let own = match scope {
            Scope::Personal => "personal, which counts as internal".into(),
            own => self.scope_now(id, own.as_str())?,
        };
        Ok(format!("Your mark of it: {own}"))
    }

    /// Makes the mark the person confirmed. Nothing in the background waits for one.
    pub(super) fn link_mark(
        &mut self,
        id: &str,
        entry: &str,
        scope: &str,
    ) -> Result<Response, String> {
        let other = linked_or_asking(&self.linking_store(id)?, entry)?;
        let scope = Scope::parse(scope)?;
        self.fleet_db()?.set_link_mark(&other.id, entry, scope)?;
        self.links_answer(id)
    }

    /// Hands a record the founder signed to the network's members, and has the background round show
    /// it to the other network.
    fn link_signed(&mut self, id: &str, record: &FleetRecord) -> Result<(), String> {
        let sync = self.network_sync()?;
        start_network_push(&sync, id, record);
        sync.start_link_round();
        Ok(())
    }

    /// The store of a network this computer is a member of, the personal one too.
    pub(super) fn linking_store(&mut self, id: &str) -> Result<FleetDb, String> {
        self.require_member_network(id)?;
        let path = self.index_file()?;
        let row = self.fleet_db()?.network(id)?;
        Ok(open(&path, &row)?)
    }

    pub(super) fn linking_key(&mut self, id: &str) -> Result<radio_link::SecretKey, String> {
        let row = self.fleet_db()?.network(id)?;
        let dir = self.link_dir.as_deref().ok_or("the link is not set up")?;
        Ok(own_key(dir, &row)?)
    }

    fn linking_founder(&mut self, id: &str) -> Result<(FleetDb, radio_link::SecretKey), String> {
        let (db, key) = (self.linking_store(id)?, self.linking_key(id)?);
        let founder = db.fleet()?.map(|record| record.body.founder);
        if founder != Some(key.public().to_string()) {
            return Err(FOUNDER_ONLY.into());
        }
        Ok((db, key))
    }

    fn require_same_mark(&mut self, id: &str, other: &str, entry: &str) -> Result<(), String> {
        let path = self.index_file()?;
        let index = self.fleet_db()?;
        let marks = Marks {
            index: &index,
            index_path: &path,
        };
        match marks.why_not(id, other, entry)? {
            Some(why) => Err(why.refusal().into()),
            None => Ok(()),
        }
    }

    /// The entry of the link between `network` and `other` while it counts on this computer, by its
    /// own marks and what its stores say now; else why it doesn't.
    pub(super) fn counting_link(
        &mut self,
        network: &str,
        other: &str,
    ) -> Result<Result<String, WhyNot>, String> {
        let db = self.linking_store(network)?;
        let path = self.index_file()?;
        let index = self.fleet_db()?;
        let marks = Marks {
            index: &index,
            index_path: &path,
        };
        Ok(marks.counting(network, &db, other)?)
    }

    /// Refuses a room of `network` shared with `other` unless this computer is in both and their link
    /// counts here (SECURITY N7), and answers that link's entry.
    pub(super) fn require_shared_link(
        &mut self,
        network: &str,
        other: &str,
    ) -> Result<String, String> {
        if network == "local" {
            return Err(LOCAL_ROOM.into());
        }
        if !radio_rooms::is_network_id(other) {
            return Err("not a network".into());
        }
        for id in [network, other] {
            self.require_room_network(id)?;
            self.require_member_network(id)?;
        }
        self.counting_link(network, other)?.map_err(|why| {
            match why {
                WhyNot::NotAgreed => NOTHING_LINKED,
                // This computer is in both: the link is with that id under another founder or
                // recovery key, or what is kept of it can't be read.
                WhyNot::NoMark => NOT_THAT_RECORD,
                why => why.refusal(),
            }
            .into()
        })
    }

    /// Refuses `computer` in a room of `network` shared with `other` unless it is a member of `other`
    /// by a card that counts now, which every Radio in the room can check for itself (D72). Without one
    /// this computer signs it, when it may, or has the linked network asked in the background.
    pub(super) fn require_linked_member(
        &mut self,
        network: &str,
        other: &str,
        computer: &radio_link::EndpointId,
    ) -> Result<(), String> {
        let entry = self.require_shared_link(network, other)?;
        let (theirs, own) = (self.linking_store(other)?, self.linking_key(other)?);
        if own.public() == *computer {
            return Err(HERE_ALREADY.into());
        }
        let mut members = self.linking_store(network)?;
        let (key, at) = (computer.to_string(), now()?);
        let shown = members.linked_member(&entry, &key, at)?;
        match theirs.standing(computer)? {
            // A card outlasts a removal; what this computer knows of one counts at once.
            Standing::Refused => return Err(NOT_NETWORK_MEMBER.into()),
            _ if shown => return Ok(()),
            Standing::Unknown => return Err(NO_CARD.into()),
            Standing::Accepted => {}
        }
        // An error is that this computer may not sign.
        if let Ok(cards) = theirs.sign_member_cards(&own, std::slice::from_ref(&key), at) {
            members.apply_member_cards(&cards, at)?;
            if members.linked_member(&entry, &key, at)? {
                return Ok(());
            }
        }
        let sync = self.network_sync()?;
        links(&sync)
            .wanted
            .entry((other.to_owned(), network.to_owned()))
            .or_default()
            .insert(key);
        sync.start_link_round();
        Err(CARD_ASKED.into())
    }

    pub(super) fn index_file(&self) -> Result<PathBuf, String> {
        Ok(self.fleet_db_path.clone().ok_or("the link is not set up")?)
    }

    /// What every one of these ops answers: the network's links and the asks that wait, as they are
    /// after it.
    fn links_answer(&mut self, id: &str) -> Result<Response, String> {
        let db = self.linking_store(id)?;
        let path = self.index_file()?;
        // Read before the index is: a link that stops waits for work that may be reading the index,
        // with the links locked.
        let handed: HashMap<_, _> = {
            let links = self.network_links.lock();
            let links = links.unwrap_or_else(std::sync::PoisonError::into_inner);
            let own = links.handing.iter().filter(|((asks, _), _)| asks == id);
            own.map(|((_, other), handing)| {
                (
                    other.clone(),
                    (handing.signature.clone(), handing.delivered),
                )
            })
            .collect()
        };
        let index = self.fleet_db()?;
        let marks = Marks {
            index: &index,
            index_path: &path,
        };
        let own = db.fleet()?.map(|record| record.body.link_entry());
        let mut network_links = vec![];
        for link in db.linked_networks()? {
            let (agreed, why) = marks.standing(id, own.as_deref(), &link)?;
            let why = shown(why);
            let (network, name, founder) = link
                .record
                .map(|record| (record.body.id, record.body.name, record.body.founder))
                .map_or((None, None, None), |(id, name, founder)| {
                    (Some(id), Some(name), Some(founder))
                });
            network_links.push(NetworkLink {
                entry: link.entry,
                network,
                name,
                founder,
                agreed,
                counts: why.is_none(),
                why_not: why.map(WhyNot::word),
            });
        }
        let mut asks = vec![];
        for ask in db.link_asks()? {
            let entry = ask.body.record.body.link_entry();
            let body = ask.body.record.body;
            asks.push(NetworkLinkAsk {
                own: false,
                why_not: marks.shown_why(id, &body.id, &entry).map(WhyNot::word),
                network: body.id,
                name: Some(body.name),
                founder: Some(body.founder),
                computer: ask.body.from,
                entry,
                to: ask.body.to,
                delivered: None,
            });
        }
        for (other, ask) in db.open_link_asks()? {
            let theirs = marks.member(&other).ok().flatten();
            let theirs = theirs.and_then(|(_, db)| Some(db.fleet().ok()??.body));
            let handing = handed.get(&other);
            asks.push(NetworkLinkAsk {
                own: true,
                why_not: shown(marks.why_not_ask(id, &other, &ask.body.to)).map(WhyNot::word),
                network: other,
                name: theirs.as_ref().map(|body| body.name.clone()),
                founder: theirs.map(|body| body.founder),
                entry: ask.body.record.body.link_entry(),
                computer: ask.body.from,
                to: ask.body.to,
                delivered: handing
                    .filter(|(signature, _)| *signature == ask.signature)
                    .and_then(|(_, delivered)| *delivered),
            });
        }
        Ok(Response {
            network_links: Some(network_links),
            network_link_asks: Some(asks),
            ..success()
        })
    }

    /// Starts the background round when it is due, from the serve loop. A computer with no networks
    /// gets no index for it.
    pub(super) fn link_networks(&mut self) {
        if self
            .networks_linked
            .is_some_and(|at| at.elapsed() < LINK_ROUND)
            || self.no_index()
        {
            return;
        }
        self.networks_linked = Some(Instant::now());
        if let Ok(sync) = self.network_sync() {
            sync.start_link_round();
        }
    }
}

/// A question's lines for the other network of a link, as its own founder signed it.
fn other_lines(other: &FleetBody) -> [String; 4] {
    [
        format!("Other network: {}", other.id),
        format!("Its name for itself: {}", in_quotes(&other.name)),
        format!(
            "Its founder, by fingerprint: {}",
            radio_link::participant::fingerprint(&other.founder)
        ),
        link_line(other),
    ]
}

fn link_line(other: &FleetBody) -> String {
    format!("Link: {}", other.link_entry())
}

/// The ask the founder was shown; another in its place isn't it.
fn waiting(db: &FleetDb, computer: &str, entry: &str) -> Result<LinkAsk, String> {
    db.link_asks()?
        .into_iter()
        .find(|ask| ask.body.from == computer && ask.body.record.body.link_entry() == entry)
        .ok_or_else(|| NOT_ASKED.into())
}

/// The network that `entry` is for, as its own founder signed it: one linked with the network whose
/// store `db` is, or one whose ask waits there.
fn linked_or_asking(db: &FleetDb, entry: &str) -> Result<FleetBody, String> {
    let linked = db.linked_networks()?;
    let link = linked.into_iter().find(|link| link.entry == entry);
    let unlinked = link.is_none();
    // The newest record may name a founder the entry isn't for.
    let of = |body: &FleetBody| body.link_entry() == entry;
    let body = link.and_then(|link| Some(link.record?.body)).filter(of);
    let asks = db.link_asks()?.into_iter();
    let mut asks = asks.map(|ask| ask.body.record.body);
    body.or_else(|| asks.find(of))
        .ok_or_else(|| if unlinked { NOT_LINKED } else { NO_RECORD }.into())
}

fn links(sync: &NetworkSync) -> std::sync::MutexGuard<'_, NetworkLinks> {
    sync.links
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl NetworkSync {
    /// Does what is due between the networks this computer is in, on a thread of its own. Asked for
    /// again while it runs, it goes round once more.
    pub(super) fn start_link_round(&self) {
        {
            let mut links = links(self);
            let running = links.linking.is_some();
            links.linking = Some(running);
            if running {
                return;
            }
        }
        let sync = self.clone();
        let started = std::thread::Builder::new()
            .name("radio-network-linking".into())
            .spawn(move || {
                loop {
                    if let Err(error) = sync.link_round() {
                        sync.log
                            .event("network", "linking_off", &[("error", Field::Text(error))]);
                    }
                    let running = &mut links(&sync).linking;
                    if *running != Some(true) {
                        *running = None;
                        return;
                    }
                    *running = Some(false);
                }
            });
        if started.is_err() {
            links(self).linking = None;
        }
    }

    /// Signs this founder's side of what the other founder agreed to, shows each network the record
    /// of the ones it links with, renews the cards that the rooms shared here need, and hands over the
    /// asks that have not arrived. The last two can wait for a computer that is off, so they hold up
    /// neither of the others, and each stops after what it is at when another round is asked for. That
    /// one goes on with what comes after it, so no network keeps the others' waiting.
    pub(super) fn link_round(&self) -> Result<(), &'static str> {
        let index = open_store(&self.index_path)?;
        if index.shared_computer()? {
            return Ok(());
        }
        let marks = Marks {
            index: &index,
            index_path: &self.index_path,
        };
        let mut member = vec![];
        for row in index.networks()? {
            // One store that can't be read is no reason to leave the others out.
            if matches!(marks.member(&row.id), Ok(Some(_))) {
                member.push(row.id);
            }
        }
        for id in &member {
            self.settle(&marks, id)
                .unwrap_or_else(|error| self.linking_failed(id, error));
        }
        for to in &member {
            self.show_linked(&marks, to, &member)
                .unwrap_or_else(|error| self.linking_failed(to, error));
        }
        self.renew_cards(&marks);
        let mut asks = vec![];
        for id in &member {
            match open_asks(&marks, id) {
                Ok(open) => asks.extend(open),
                Err(error) => self.linking_failed(id, error),
            }
        }
        self.hand_asks(&marks, asks);
        Ok(())
    }

    fn linking_failed(&self, id: &str, error: &str) {
        self.log.event(
            "network",
            "linking",
            &[("network", Field::Text(id)), ("error", Field::Text(error))],
        );
    }

    /// Agreeing is signing, so this computer's marks are checked again before its founder does.
    pub(super) fn settle(&self, marks: &Marks, id: &str) -> Result<(), &'static str> {
        let row = marks.index.network(id)?;
        let mut db = open(&self.index_path, &row)?;
        for (other, ask) in db.open_link_asks()? {
            // A relay change under way signs the next record too; this waits for the next round.
            let Ok(_guard) = relay_ops::RelayGuard::take(self.changes.clone(), id, false) else {
                return Ok(());
            };
            if marks.why_not_ask(id, &other, &ask.body.to)?.is_some() {
                continue;
            }
            let theirs = marks.store(&other)?.fleet()?;
            let theirs = theirs.ok_or("no such network")?;
            let key = own_key(&self.link_dir, &row)?;
            if let Some(record) = db.settle_link_ask(&key, &theirs)? {
                links(self).handing.remove(&(id.to_owned(), other));
                start_network_push(self, id, &record);
            }
        }
        Ok(())
    }

    /// Shows the network `to` the newest record of each one it links with. This computer's marks
    /// don't matter for it: they say what counts here, and a record may say that a link has ended.
    pub(super) fn show_linked(
        &self,
        marks: &Marks,
        to: &str,
        member: &[String],
    ) -> Result<(), &'static str> {
        let linked = marks.store(to)?.linked_networks()?;
        // An entry with no record here may be any network's.
        let may_be = |from: &String| {
            let mut records = linked.iter().map(|link| link.record.as_ref());
            records.any(|record| record.is_none_or(|record| record.body.id == *from))
        };
        let mut shown = Ok(());
        for from in member.iter().filter(|from| *from != to && may_be(from)) {
            shown = shown.and(self.show_one(marks, from, to));
        }
        shown
    }

    /// The one before it may have taken minutes, so whether this computer is still in both is read
    /// right before.
    fn show_one(&self, marks: &Marks, from: &str, to: &str) -> Result<(), &'static str> {
        let (Some((_, from)), Some(_)) = (marks.member(from)?, marks.member(to)?) else {
            return Ok(());
        };
        let (from, store) = (Mutex::new(from), Mutex::new(marks.store(to)?));
        // A long chain of records is read here, so not with the links locked.
        let Some(copy) = radio_link::linked_link::bring(&from, &store)? else {
            return Ok(());
        };
        let pending = self.linking(to).map(|linking| linking.pass_linked(copy));
        // Whom it can't reach reads it later, in a catch-up round of the network's own.
        if let Some(pending) = pending {
            pending?.wait()?;
        }
        Ok(())
    }

    /// Has cards signed for who is in the rooms homed here that are shared, each to show the other of
    /// the room's two networks, and for whom somebody tried to invite. One is signed when there is none
    /// that counts, and again after a week.
    fn renew_cards(&self, marks: &Marks) {
        let mut needed = self.cards_needed().into_iter().collect::<Vec<_>>();
        let last = links(self).carded.clone();
        let after = needed.partition_point(|(pair, _)| Some(pair) <= last.as_ref());
        needed.rotate_left(after);
        for (pair, mut keys) in needed {
            // Taken out first: whoever is wanted while this waits stays wanted.
            let wanted = {
                let mut links = links(self);
                links.carded = Some(pair.clone());
                links.wanted.remove(&pair).unwrap_or_default()
            };
            keys.extend(wanted.iter().cloned());
            let missing = self.renew(marks, &pair, keys).unwrap_or_else(|error| {
                self.linking_failed(&pair.0, &error);
                wanted.clone()
            });
            let mut links = links(self);
            let waiting: Vec<_> = wanted.intersection(&missing).cloned().collect();
            if !waiting.is_empty() {
                links.wanted.entry(pair).or_default().extend(waiting);
            }
            if links.linking == Some(true) {
                return;
            }
        }
    }

    /// Whose cards may be needed, by the network they are signed in and the one they are shown to.
    /// Which of a room's two networks somebody is a member of is for `renew` to see.
    fn cards_needed(&self) -> BTreeMap<Pair, BTreeSet<String>> {
        let mut needed: BTreeMap<_, _> = links(self).wanted.clone();
        let Some(path) = &self.rooms else {
            return needed;
        };
        let rooms = radio_rooms::RoomStore::open(path)
            .and_then(|store| store.shared_participants(&self.host))
            .unwrap_or_else(|error| {
                self.log
                    .event("network", "linking_off", &[("error", Field::Text(&error))]);
                vec![]
            });
        for (network, other, key) in rooms {
            for pair in [(network.clone(), other.clone()), (other, network)] {
                needed.entry(pair).or_default().insert(key.clone());
            }
        }
        needed
    }

    /// Has a card signed for each of `keys` that is a member of the first network, for the store of the
    /// second, and gives those that still have none that counts and is new enough. The pair before may
    /// have taken minutes, so the marks and memberships are read right before.
    fn renew(
        &self,
        marks: &Marks,
        (from, to): &Pair,
        keys: BTreeSet<String>,
    ) -> Result<BTreeSet<String>, String> {
        let (Some((_, theirs)), Some(_)) = (marks.member(from)?, marks.member(to)?) else {
            return Ok(BTreeSet::new());
        };
        let mut store = marks.store(to)?;
        let Ok(entry) = marks.counting(to, &store, from)? else {
            return Ok(BTreeSet::new());
        };
        let mut members = vec![];
        for key in keys {
            let Ok(id) = computer_id(&key) else {
                continue;
            };
            // This computer's own key is none here: each network knows it by the key it has there. One
            // this computer never heard of may still be shown by a card, and the signer knows more. Not
            // so the other network's own members: anyone there may hand over a card that names them, and
            // asking would tell the signer who of them is in a room.
            if match theirs.standing(&id)? {
                Standing::Accepted => true,
                Standing::Unknown => {
                    store.standing(&id)? == Standing::Unknown
                        && store.linked_member(&entry, &key, now()?)?
                }
                Standing::Refused => false,
            } {
                members.push(key);
            }
        }
        let due = store.member_cards_due(&entry, &members, now()?)?;
        if due.is_empty() {
            return Ok(BTreeSet::new());
        }
        let key = own_key(&self.link_dir, &marks.index.network(from)?)?;
        let cards = match self.linking(from) {
            Some(linking) => linking.member_cards(&key, due.clone(), now()?)?.wait()?,
            None => {
                let mut cards = vec![];
                for some in due.chunks(CARDS_MAX) {
                    cards.extend(theirs.sign_member_cards(&key, some, now()?)?);
                }
                cards
            }
        };
        store.apply_member_cards(&cards, now()?)?;
        let missing = store.member_cards_due(&entry, &due, now()?)?;
        if missing.len() < due.len() {
            self.wake_rooms();
        }
        Ok(missing.into_iter().collect())
    }

    /// Has the workers send the rooms that waited for a card.
    fn wake_rooms(&self) {
        let links = links(self);
        links.wake_rooms();
        if let Some(wake) = &links.personal_rooms {
            let _ = wake.try_send(());
        }
    }

    /// Hands over each ask that no founder's computer has answered since it was made. One before it
    /// may have taken minutes, so whether it still waits, and the marks, are read right before.
    pub(super) fn hand_asks(&self, marks: &Marks, mut asks: Vec<(Pair, LinkAsk)>) {
        asks.sort_by(|(one, _), (other, _)| one.cmp(other));
        let last = links(self).handed.clone();
        let after = asks.partition_point(|(pair, _)| Some(pair) <= last.as_ref());
        asks.rotate_left(after);
        for (pair, ask) in asks {
            let due = links(self).handing.get(&pair).is_some_and(|handing| {
                handing.signature == ask.signature && handing.delivered.is_none()
            });
            if !due || !matches!(marks.why_not_ask(&pair.0, &pair.1, &ask.body.to), Ok(None)) {
                continue;
            }
            links(self).handed = Some(pair.clone());
            // Any other error may pass: the founder's computer is off, or busy.
            let delivered = match self.hand(marks, &pair.1, &ask) {
                Ok(()) => Some(true),
                Err(radio_link::wire::NOT_KEPT) => Some(false),
                Err(_) => None,
            };
            let mut links = links(self);
            let again = links.linking == Some(true);
            let taken_back = match links.handing.get_mut(&pair) {
                Some(handing) => {
                    if handing.signature == ask.signature {
                        handing.delivered = delivered;
                    }
                    false
                }
                None => true,
            };
            drop(links);
            // It may have arrived after the word that it was taken back.
            if taken_back {
                self.take_back(&pair.0, &pair.1, &ask);
            }
            if again {
                return;
            }
        }
    }

    /// Hands an ask to the other network's founder, which may be this computer.
    fn hand(&self, marks: &Marks, other: &str, ask: &LinkAsk) -> Result<(), &'static str> {
        let mut db = marks.store(other)?;
        if founded_here(&db, ask)? {
            let own = ask.body.from.parse().map_err(|_| NOT_ASKED)?;
            return db
                .take_link_ask(ask, &own)
                .map(drop)
                .map_err(|_| radio_link::wire::NOT_KEPT);
        }
        drop(db);
        let linking = self.linking(other);
        let linking = linking.ok_or("the network's link is not running")?;
        linking.ask_to_link(ask)?.wait()
    }

    /// What the links of the network `id` go over here, when its own link is up.
    pub(super) fn linking(&self, id: &str) -> Option<Linking> {
        let of_its_own = links(self).node(id).map(|node| node.linking());
        of_its_own.or_else(|| self.personal_linking(id))
    }

    /// The same, only when `id` is the personal network. It is asked for with the links not locked:
    /// that network's store is the index, and work that holds it may wait for them.
    pub(super) fn personal_linking(&self, id: &str) -> Option<Linking> {
        let personal = links(self).personal.clone();
        personal.filter(|linking| linking.runs(id))
    }

    /// Tells the other founder that an ask is taken back. It is closed here already, so nothing
    /// depends on that: it goes on in the background, and one that is off keeps the ask.
    fn take_back(&self, id: &str, other: &str, ask: &LinkAsk) {
        let store = open_store(&self.index_path)
            .and_then(|index| open(&self.index_path, &index.network(other)?));
        let Ok(mut db) = store else {
            return;
        };
        if founded_here(&db, ask).unwrap_or(false) {
            if let Ok(own) = ask.body.from.parse() {
                let _ = db.take_back_link_ask(&own, id);
            }
        } else if let Some(linking) = self.linking(other) {
            let _ = linking.take_back_link_ask(id);
        }
    }
}

fn open_asks(marks: &Marks, id: &str) -> Result<Vec<(Pair, LinkAsk)>, &'static str> {
    let asks = marks.store(id)?.open_link_asks()?.into_iter();
    Ok(asks
        .map(|(other, ask)| ((id.to_owned(), other), ask))
        .collect())
}

/// Whether the computer that made `ask` founded the network whose store `db` is.
fn founded_here(db: &FleetDb, ask: &LinkAsk) -> Result<bool, &'static str> {
    Ok(db
        .fleet()?
        .is_some_and(|record| record.body.founder == ask.body.from))
}

fn open_store(path: &Path) -> Result<FleetDb, &'static str> {
    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Err("no such network");
    }
    FleetDb::open_existing(path)
}
