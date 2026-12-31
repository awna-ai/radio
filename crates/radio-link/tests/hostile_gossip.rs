//! A member of a fleet whose program is not Radio, on the fleet's topic. It has that member's key,
//! so it is let in, and what it says there is what no Radio would. The computer it says it to is a
//! real one.
mod common;

use common::{
    SHA, WAIT, bounded,
    hostile::{Elsewhere, Gossiper, Pourer, Pours, Squatter, closing_each},
};
use iroh::{EndpointAddr, TransportAddr};
use radio_link::{
    EndpointId, SecretKey,
    admit::Limits,
    computer_record::{self, ComputerBody, ComputerRecord},
    fleet::FleetRecord,
    fleet_db::{Applied, FleetDb, State},
    handler::NoHandlers,
    link::Local,
    membership::{self, RecordBody, SignedRecord},
    node::Node,
    topic::{Announcement, TOPIC_MESSAGE_MAX, TopicMessage, announce},
};
use std::{
    collections::HashSet,
    net::{SocketAddr, UdpSocket},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "radio-hostile-gossip-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
    fn store(&self) -> PathBuf {
        self.0.join("fleet.db")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fleet and its founder's key. The founder's computer runs only where a test starts it.
struct Fleet {
    founder: SecretKey,
    record: FleetRecord,
}

impl Fleet {
    fn new() -> Self {
        let (dir, founder) = (Dir::new(), SecretKey::generate());
        let mut db = FleetDb::open(&dir.store()).unwrap();
        let (record, _) = db.found(&founder, "orchard", &dir.0.join("link")).unwrap();
        Self { founder, record }
    }

    fn id(&self) -> &str {
        &self.record.body.id
    }

    fn introduction(&self, inviter: &SecretKey, counter: u64, newcomer: &SecretKey) -> RecordBody {
        let (name, addrs) = ("cedar", ["127.0.0.1:9".parse().unwrap()]);
        let by = inviter.public().to_string();
        RecordBody::Introduction {
            fleet: self.id().into(),
            counter,
            newcomer: newcomer.public().to_string(),
            name: name.into(),
            addrs: addrs.to_vec(),
            consent: membership::consent(newcomer, self.id(), &by, name, &addrs),
            inviter: by,
        }
    }

    fn removal(&self, signer: &SecretKey, counter: u64, subject: &SecretKey) -> RecordBody {
        RecordBody::Removal {
            fleet: self.id().into(),
            signer: signer.public().to_string(),
            counter,
            subject: subject.public().to_string(),
        }
    }

    /// What the computer of `key` says of its record's `version`.
    fn announced(&self, key: &SecretKey, version: u64) -> Announcement {
        announce(&self.computer(key, version), key)
    }

    fn computer(&self, key: &SecretKey, version: u64) -> ComputerRecord {
        computer_record::sign(
            ComputerBody {
                fleet: self.id().into(),
                key: key.public().to_string(),
                version,
                name: "birch".into(),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            key,
        )
    }
}

fn record(record: SignedRecord) -> Vec<u8> {
    TopicMessage::Record(record).encode().unwrap()
}

fn announcement(announcement: Announcement) -> Vec<u8> {
    TopicMessage::Announcement(announcement).encode().unwrap()
}

struct Computer {
    node: Node,
    key: SecretKey,
    db: Arc<Mutex<FleetDb>>,
    dir: Dir,
}

impl Computer {
    /// A computer of `fleet` that has each of `members` on its list, let in, with that address.
    fn new(
        fleet: &Fleet,
        key: SecretKey,
        name: &str,
        members: &[(&SecretKey, &str, Option<SocketAddr>)],
        limits: Limits,
    ) -> Self {
        let dir = Dir::new();
        let mut db = FleetDb::open(&dir.store()).unwrap();
        db.found(&key, name, &dir.0.join("link")).unwrap();
        // Its store as a join would have left it: a fleet's, and this one's.
        let conn = rusqlite::Connection::open(dir.store()).unwrap();
        let record = serde_json::to_string(&fleet.record).unwrap();
        conn.execute("UPDATE fleet SET record = ?1", [record])
            .unwrap();
        conn.execute("UPDATE networks SET id = ?1", [fleet.id()])
            .unwrap();
        seat(&dir, fleet, members);
        let db = Arc::new(Mutex::new(db));
        let node = Node::start(
            key.clone(),
            &["127.0.0.1:0".parse().unwrap()],
            db.clone(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: name.into(),
                sha: SHA.into(),
                clients: None,
            },
            limits,
            Arc::new(NoHandlers),
            None,
            None,
        )
        .unwrap();
        Self { node, key, db, dir }
    }

    fn at(&self) -> EndpointAddr {
        EndpointAddr::from_parts(
            self.node.id(),
            self.node.addrs().into_iter().map(TransportAddr::Ip),
        )
    }

    fn addr(&self) -> Option<SocketAddr> {
        self.node.addrs().first().copied()
    }

    fn neighbors(&self) -> HashSet<EndpointId> {
        self.node.link().topic_neighbors().into_iter().collect()
    }

    fn state(&self, key: &SecretKey) -> Option<State> {
        let computers = self.db.lock().unwrap().computers().unwrap();
        computers
            .into_iter()
            .find(|row| row.key == key.public().to_string())
            .map(|row| row.state)
    }

    /// The version `key`'s computer last said its record is at.
    fn told(&self, key: &SecretKey) -> Option<u64> {
        let db = self.db.lock().unwrap();
        db.announcement(&key.public())
            .unwrap()
            .map(|held| held.version)
    }

    /// Every row of its store, but for when a computer was last connected and from where.
    fn everything(&self) -> Vec<String> {
        let conn = rusqlite::Connection::open(self.dir.store()).unwrap();
        let names: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut rows = Vec::new();
        for table in names {
            let mut all = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns: Vec<_> = (0..all.column_count())
                .filter(|at| !all.column_name(*at).unwrap().starts_with("last_"))
                .collect();
            let read = all
                .query_map([], |row| {
                    columns
                        .iter()
                        .map(|at| row.get::<_, rusqlite::types::Value>(*at))
                        .collect::<Result<Vec<_>, _>>()
                })
                .unwrap();
            rows.extend(read.map(|row| format!("{table}: {:?}", row.unwrap())));
        }
        rows
    }
}

impl Computer {
    /// The table of each row that was not in `before`; fails if one that was is gone.
    #[track_caller]
    fn new_rows(&self, before: &[String]) -> Vec<String> {
        let after = self.everything();
        let gone: Vec<_> = before.iter().filter(|row| !after.contains(row)).collect();
        assert!(gone.is_empty(), "changed or gone: {gone:#?}");
        after
            .iter()
            .filter(|row| !before.contains(row))
            .map(|row| row.split(':').next().unwrap().into())
            .collect()
    }
}

/// Puts `members` on the list of the store in `dir`. Only the founder may let others in there.
fn seat(dir: &Dir, fleet: &Fleet, members: &[(&SecretKey, &str, Option<SocketAddr>)]) {
    let conn = rusqlite::Connection::open(dir.store()).unwrap();
    for (key, name, addr) in members {
        conn.execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
             VALUES (?1, ?2, 'accepted', NULL, ?3, ?4, 10.0)",
            rusqlite::params![
                key.public().to_string(),
                name,
                key.public() == fleet.founder.public(),
                serde_json::to_string(&addr.iter().collect::<Vec<_>>()).unwrap()
            ],
        )
        .unwrap();
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[track_caller]
fn within(limit: Duration, what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn what_a_member_makes_up_on_the_topic_changes_nothing() {
    let fleet = Fleet::new();
    let [wren, birch, stranger, cedar] = [(); 4].map(|()| SecretKey::generate());
    let garden = Computer::new(
        &fleet,
        SecretKey::generate(),
        "garden",
        &[
            (&fleet.founder, "orchard", None),
            (&wren, "wren", None),
            (&birch, "birch", None),
        ],
        Limits::default(),
    );
    let elsewhere = Elsewhere::new();
    let on = &elsewhere.handle;
    let member = on.block_on(Gossiper::new(wren.clone(), fleet.id(), garden.at()));
    let other = Fleet::new();
    let mut unwilling = fleet.introduction(&wren, 3, &cedar);
    if let RecordBody::Introduction { consent, .. } = &mut unwilling {
        *consent = "0".repeat(128);
    }
    let own_words = |by: &SecretKey, body| record(membership::sign(body, by));
    let made_up = [
        // The founder's word, or another member's, in the member's own hand.
        own_words(&wren, fleet.removal(&fleet.founder, 1, &birch)),
        own_words(&wren, fleet.introduction(&fleet.founder, 2, &cedar)),
        own_words(&wren, fleet.removal(&birch, 1, &birch)),
        announcement(announce(&fleet.computer(&birch, 9), &wren)),
        // Its own word on what it has no say in.
        own_words(&wren, fleet.removal(&wren, 1, &birch)),
        own_words(&wren, fleet.removal(&wren, 2, &garden.key)),
        own_words(&wren, unwilling),
        // The word of a computer nobody let in.
        own_words(&stranger, fleet.introduction(&stranger, 1, &cedar)),
        own_words(&stranger, fleet.removal(&stranger, 2, &stranger)),
        announcement(fleet.announced(&stranger, 9)),
        // The founder's own word, for another fleet.
        own_words(&fleet.founder, other.removal(&fleet.founder, 3, &birch)),
        announcement(other.announced(&birch, 9)),
        // No message at all.
        vec![0],
        vec![1],
        b"\x01{\"body\":{}}".to_vec(),
        vec![2; 136],
        vec![9; TOPIC_MESSAGE_MAX - 100],
    ];
    let before = garden.everything();
    on.block_on(async {
        for bytes in made_up {
            member.say(bytes).await;
        }
        // Said last on the same stream, so once this is kept the others were all looked at.
        member.say(announcement(fleet.announced(&wren, 1))).await;
    });
    within(WAIT, "the topic never carried the last word", || {
        garden.told(&wren) == Some(1)
    });
    assert_eq!(garden.new_rows(&before), ["announcements"]);
}

#[test]
fn what_is_out_of_date_changes_nothing_when_it_is_said_again() {
    let fleet = Fleet::new();
    let [wren, birch, cedar] = [(); 3].map(|()| SecretKey::generate());
    let garden = Computer::new(
        &fleet,
        SecretKey::generate(),
        "garden",
        &[
            (&fleet.founder, "orchard", None),
            (&wren, "wren", None),
            (&birch, "birch", None),
        ],
        Limits::default(),
    );
    let let_in = membership::sign(
        fleet.introduction(&fleet.founder, 1, &cedar),
        &fleet.founder,
    );
    let taken_out = membership::sign(fleet.removal(&fleet.founder, 2, &cedar), &fleet.founder);
    {
        let mut db = garden.db.lock().unwrap();
        let mut apply = |record| {
            db.apply(&garden.node.id(), "garden", record, now())
                .unwrap()
        };
        assert_eq!(apply(&let_in), Applied::Added { pending: false });
        assert_eq!(apply(&taken_out), Applied::Removed(cedar.public()));
        // Kept in the store alone, so no wait between two of them hides what comes next.
        db.apply_announcement(&garden.node.id(), &fleet.announced(&birch, 5))
            .unwrap();
    }
    let before = garden.everything();
    let elsewhere = Elsewhere::new();
    let on = &elsewhere.handle;
    let member = on.block_on(Gossiper::new(wren.clone(), fleet.id(), garden.at()));
    let again = |record: &SignedRecord| {
        // One more space makes it a message the topic has not carried.
        let mut bytes = TopicMessage::Record(record.clone()).encode().unwrap();
        bytes.push(b' ');
        bytes
    };
    on.block_on(async {
        for bytes in [
            again(&let_in),
            again(&taken_out),
            // The computer that was taken out is let in anew, by the member and by its own consent.
            record(membership::sign(
                fleet.introduction(&wren, 1, &cedar),
                &wren,
            )),
            announcement(fleet.announced(&birch, 4)),
            announcement(fleet.announced(&birch, 5)),
            announcement(fleet.announced(&wren, 1)),
        ] {
            member.say(bytes).await;
        }
    });
    within(WAIT, "the topic never carried the last word", || {
        garden.told(&wren) == Some(1)
    });
    assert_eq!(garden.new_rows(&before), ["announcements"]);
    assert_eq!(garden.state(&cedar), Some(State::Removed));
    // What is new still counts, whoever hands it on.
    on.block_on(member.say(announcement(fleet.announced(&birch, 6))));
    within(WAIT, "a newer version never arrived", || {
        garden.told(&birch) == Some(6)
    });
}

/// The most a flood says in the gate, where three computers in one process each keep it for 30
/// seconds: about 1 GB in all. The test is over after about 3,000.
const FLOOD: u64 = 200_000;

/// Says as much as the topic takes, until it is told to stop or has said `most`. How much that was.
struct Flood {
    said: Arc<AtomicU64>,
    over: Arc<AtomicBool>,
}

impl Flood {
    fn start(
        on: &Elsewhere,
        member: Gossiper,
        fleet: &Fleet,
        wren: &SecretKey,
        at: &SecretKey,
        most: u64,
    ) -> Self {
        let (said, over) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (count, stop) = (said.clone(), over.clone());
        let mut forged = membership::sign(fleet.removal(&fleet.founder, 1, at), wren);
        let genuine = record(membership::sign(
            fleet.introduction(&fleet.founder, 1, at),
            &fleet.founder,
        ));
        let (wren, newest) = (wren.clone(), fleet.computer(wren, 1));
        on.handle.spawn(async move {
            let mut nth: u64 = 1;
            while !stop.load(Ordering::SeqCst) && nth <= most {
                nth += 1;
                let bytes = match nth % 4 {
                    // Looked at up to its signature.
                    0 => {
                        if let RecordBody::Removal { counter, .. } = &mut forged.body {
                            *counter = nth;
                        }
                        record(forged.clone())
                    }
                    // Looked up in the store: the founder did sign it, and the computer it names is
                    // already known.
                    1 => {
                        let mut bytes = genuine.clone();
                        bytes.resize(bytes.len() + (nth / 4 % 2000) as usize, b' ');
                        bytes
                    }
                    2 => {
                        let mut body = newest.body.clone();
                        body.version = nth;
                        announcement(announce(&computer_record::sign(body, &wren), &wren))
                    }
                    // As long as one may be.
                    _ => {
                        let mut bytes = vec![9; TOPIC_MESSAGE_MAX - 100];
                        bytes[1..9].copy_from_slice(&nth.to_be_bytes());
                        bytes
                    }
                };
                member.say(bytes).await;
                count.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
            }
        });
        Self { said, over }
    }

    fn said(&self) -> u64 {
        self.said.load(Ordering::SeqCst)
    }
}

impl Drop for Flood {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
    }
}

/// A founder's computer and one more, each with the other's address, a member that floods the
/// second, and one with no address that the founder may take out.
struct Flooded {
    fleet: Fleet,
    orchard: Computer,
    garden: Computer,
    cedar: SecretKey,
    wren: SecretKey,
    elsewhere: Elsewhere,
    member: Gossiper,
}

impl Flooded {
    fn new() -> Self {
        let fleet = Fleet::new();
        let [wren, cedar, own] = [(); 3].map(|()| SecretKey::generate());
        let orchard = Computer::new(
            &fleet,
            fleet.founder.clone(),
            "orchard",
            &[(&own, "garden", None), (&cedar, "cedar", None)],
            Limits::default(),
        );
        let garden = Computer::new(
            &fleet,
            own,
            "garden",
            &[
                (&fleet.founder, "orchard", orchard.addr()),
                (&wren, "wren", None),
                (&cedar, "cedar", None),
            ],
            Limits {
                topic_catch_up: Duration::from_secs(1),
                ..Limits::default()
            },
        );
        // Known to the founder's computer from here on, so what it tells the others goes there too.
        rusqlite::Connection::open(orchard.dir.store())
            .unwrap()
            .execute(
                "UPDATE computers SET addrs = ?1 WHERE name = 'garden'",
                [serde_json::to_string(&garden.node.addrs()).unwrap()],
            )
            .unwrap();
        orchard.node.link().refresh_addresses(&orchard.db);
        within(WAIT, "the two never met", || {
            garden.neighbors().contains(&orchard.node.id())
                && orchard.neighbors().contains(&garden.node.id())
        });
        let elsewhere = Elsewhere::new();
        let member =
            elsewhere
                .handle
                .block_on(Gossiper::new(wren.clone(), fleet.id(), garden.at()));
        Self {
            fleet,
            orchard,
            garden,
            cedar,
            wren,
            elsewhere,
            member,
        }
    }

    fn flood(&self, most: u64) -> Flood {
        Flood::start(
            &self.elsewhere,
            self.member.clone(),
            &self.fleet,
            &self.wren,
            &self.cedar,
            most,
        )
    }

    /// The founder's computer signs its next record and says so on the topic.
    fn publish(&self) -> ComputerRecord {
        let record = self
            .orchard
            .db
            .lock()
            .unwrap()
            .resign(
                &self.orchard.key,
                "orchard",
                &self.orchard.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
        self.orchard.node.publish(record.clone());
        record
    }

    /// Whether the other one heard of `record`: from the topic, or by comparing what the two hold.
    fn heard(&self, record: &ComputerRecord) -> bool {
        let db = self.garden.db.lock().unwrap();
        let id = self.orchard.node.id();
        db.announcement(&id)
            .unwrap()
            .is_some_and(|a| a.matches(record))
            || db.computer_record(&id).unwrap().as_ref() == Some(record)
    }
}

#[test]
fn a_flooded_computer_still_hears_the_others() {
    let it = Flooded::new();
    let flood = it.flood(FLOOD);
    within(WAIT, "the flood never began", || flood.said() > 500);
    let record = it.publish();
    within(Duration::from_secs(60), "the record never arrived", || {
        it.heard(&record)
    });
    let told = it
        .orchard
        .node
        .remove(&it.cedar.public().to_string(), now());
    assert_eq!(told, Ok(1));
    within(Duration::from_secs(60), "the removal never arrived", || {
        it.garden.state(&it.cedar) == Some(State::Removed)
    });
    assert!(
        flood.said() < FLOOD,
        "the flood ended before the removal arrived"
    );
    // Of all that was said, one line is kept: the first version the member gave of its own record.
    let mine = it.wren.public().to_string();
    let kept: Vec<_> = it
        .garden
        .everything()
        .into_iter()
        .filter(|row| row.contains(&mine) && !row.starts_with("computers:"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(it.garden.told(&it.wren), Some(2));
}

/// A computer, and a member that pours messages on it.
struct Poured {
    _garden: Computer,
    member: Pourer,
    _elsewhere: Elsewhere,
    _fleet: Fleet,
}

impl Poured {
    fn new(how: Pours) -> Self {
        let fleet = Fleet::new();
        let wren = SecretKey::generate();
        let garden = Computer::new(
            &fleet,
            SecretKey::generate(),
            "garden",
            &[(&wren, "wren", None)],
            Limits::default(),
        );
        let elsewhere = Elsewhere::new();
        let member = elsewhere.handle.block_on(Pourer::new(
            wren,
            fleet.id(),
            garden.at(),
            TOPIC_MESSAGE_MAX - 100,
            how,
        ));
        Self {
            _garden: garden,
            member,
            _elsewhere: elsewhere,
            _fleet: fleet,
        }
    }

    /// What gets through in five seconds: no more than the 1 MiB a computer has at first and then
    /// 64 KiB a second. The margin is for a slow machine.
    #[track_caller]
    fn is_held_to_the_rate(&self) -> u64 {
        std::thread::sleep(Duration::from_secs(5));
        let sent = self.member.sent();
        assert!(sent < 2 << 20, "{sent} bytes got through");
        sent
    }
}

#[test]
fn a_member_that_pours_is_held_to_the_rate() {
    let it = Poured::new(Pours::OnOne);
    within(WAIT, "nothing got through", || it.member.sent() > 0);
    let sent = it.is_held_to_the_rate();
    assert!(sent > 512 << 10, "only {sent} bytes got through");
}

#[test]
fn a_member_gets_no_more_through_on_many_connections() {
    let it = Poured::new(Pours::OnMany(100 << 10));
    within(WAIT, "nothing got through", || it.member.sent() > 0);
    let sent = it.is_held_to_the_rate();
    assert!(sent > 512 << 10, "only {sent} bytes got through");
}

#[test]
fn a_member_gets_no_more_through_by_resetting_a_stream() {
    let it = Poured::new(Pours::AfterReset);
    within(WAIT, "no stream was reset", || it.member.reset() > 0);
    it.is_held_to_the_rate();
}

#[test]
fn invented_computers_are_never_dialed_and_hide_nobody() {
    let fleet = Fleet::new();
    let [wren, own] = [(); 2].map(|()| SecretKey::generate());
    // Anything sent to a computer the member made up would arrive here.
    let nowhere = UdpSocket::bind("127.0.0.1:0").unwrap();
    nowhere.set_nonblocking(true).unwrap();
    let garden = Computer::new(
        &fleet,
        own.clone(),
        "garden",
        &[(&wren, "wren", None)],
        Limits {
            topic_refill: Duration::from_millis(1500),
            ..Limits::default()
        },
    );
    let elsewhere = Elsewhere::new();
    let _member = elsewhere.handle.block_on(Squatter::new(
        wren.clone(),
        fleet.id(),
        garden.at(),
        Some(nowhere.local_addr().unwrap()),
    ));
    // The topic asks a computer it was told of to be its neighbour, each time it has a place.
    within(WAIT, "nobody made up was ever asked", || {
        garden.node.link().topic_dials() >= 20
    });
    assert_eq!(garden.neighbors(), HashSet::from([wren.public()]));
    // The founder's computer has no address for it, so it is for this one to find it.
    let orchard = Computer::new(
        &fleet,
        fleet.founder.clone(),
        "orchard",
        &[(&own, "garden", None)],
        Limits::default(),
    );
    seat(
        &garden.dir,
        &fleet,
        &[(&fleet.founder, "orchard", orchard.addr())],
    );
    within(WAIT, "the founder's computer was never found", || {
        garden.neighbors().contains(&orchard.node.id())
    });
    let mut arrived = [0; 1500];
    assert_eq!(
        nowhere.recv(&mut arrived).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn members_that_hold_every_place_cannot_hide_a_removal_or_stay_once_blocked() {
    let fleet = Fleet::new();
    let [birch, cedar, own] = [(); 3].map(|()| SecretKey::generate());
    let keys = [(); 5].map(|()| SecretKey::generate());
    let names: Vec<_> = (0..keys.len()).map(|nth| format!("wren-{nth}")).collect();
    let mut members: Vec<_> = keys
        .iter()
        .zip(&names)
        .map(|(key, name)| (key, &name[..], None))
        .collect();
    members.extend([(&fleet.founder, "orchard", None), (&cedar, "cedar", None)]);
    let garden = Computer::new(
        &fleet,
        own.clone(),
        "garden",
        &members,
        Limits {
            topic_refill: Duration::from_millis(1500),
            ..Limits::default()
        },
    );
    let elsewhere = Elsewhere::new();
    let on = &elsewhere.handle;
    // The first also names computers it made up, so the ones gossip tries next are of its choosing.
    let nowhere = UdpSocket::bind("127.0.0.1:0").unwrap();
    let made_up = nowhere.local_addr().unwrap();
    let hold: Vec<_> = keys
        .iter()
        .enumerate()
        .map(|(nth, key)| {
            let inventing = (nth == 0).then_some(made_up);
            on.block_on(Squatter::new(
                key.clone(),
                fleet.id(),
                garden.at(),
                inventing,
            ))
        })
        .collect();
    let all: HashSet<_> = keys.iter().map(SecretKey::public).collect();
    within(WAIT, "they never held every place", || {
        garden.neighbors() == all
    });
    // The founder's computer isn't on the topic. It tells each member itself.
    let removal = membership::sign(fleet.removal(&fleet.founder, 1, &cedar), &fleet.founder);
    on.block_on(async {
        let book = common::Book::new();
        book.set(garden.node.id(), radio_link::admit::Standing::Accepted);
        let (founder, _events) =
            common::bind_key(fleet.founder.clone(), book, Limits::default()).await;
        let peer = bounded(founder.dial(garden.node.id(), &garden.node.addrs()))
            .await
            .unwrap();
        bounded(peer.send_record(&removal)).await.unwrap();
        founder.close().await;
    });
    within(WAIT, "the removal never arrived", || {
        garden.state(&cedar) == Some(State::Removed)
    });
    assert_eq!(garden.neighbors(), all);
    let dials = garden.node.link().topic_dials();
    for key in &keys {
        garden.node.block(&key.public().to_string()).unwrap();
    }
    let other = Computer::new(
        &fleet,
        birch.clone(),
        "birch",
        &[(&own, "garden", None)],
        Limits::default(),
    );
    seat(&garden.dir, &fleet, &[(&birch, "birch", other.addr())]);
    let only = HashSet::from([birch.public()]);
    within(WAIT, "nobody else ever got a place", || {
        garden.neighbors() == only
    });
    // The places they left went to the made up ones first, and none of those is there.
    within(WAIT, "nobody made up was ever asked", || {
        garden.node.link().topic_dials() >= dials + 10
    });
    // They go on asking, and get no further.
    let asked = |hold: &[Squatter]| hold.iter().map(Squatter::taken).sum::<u64>();
    let before = asked(&hold);
    within(WAIT, "they gave up", || asked(&hold) >= before + 10);
    assert_eq!(garden.neighbors(), only);
}

/// The memory this process holds, in KiB.
fn memory() -> u64 {
    let ps = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(ps.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// What a flood costs, for the rows on it in `.ai/SECURITY.md`. Three computers are in this
/// process: the member, the one it sends to, and the neighbour that one passes each message on to.
/// `cargo test --release -p radio-link --test hostile_gossip -- --ignored --nocapture flood`.
#[test]
#[ignore]
fn a_flood_measured() {
    let it = Flooded::new();
    let (began, before) = (Instant::now(), memory());
    let flood = it.flood(u64::MAX);
    let record = it.publish();
    for nth in 1..=9 {
        std::thread::sleep(Duration::from_secs(5));
        eprintln!(
            "after {:?}: said {}, memory {} KiB more, heard {}",
            began.elapsed(),
            flood.said(),
            memory().saturating_sub(before),
            it.heard(&record)
        );
        if nth == 6 {
            let asked = Instant::now();
            let told = it
                .orchard
                .node
                .remove(&it.cedar.public().to_string(), now());
            within(Duration::from_secs(60), "the removal never arrived", || {
                it.garden.state(&it.cedar) == Some(State::Removed)
            });
            eprintln!("a removal: {told:?} in {:?}", asked.elapsed());
        }
    }
    drop(flood);
    std::thread::sleep(Duration::from_secs(100));
    eprintln!(
        "100 s later: memory {} KiB more",
        memory().saturating_sub(before)
    );
}

/// What it costs when the member writes the topic's frames itself, as fast as they are taken: the
/// longest messages, then the shortest, which take the most memory for their length. Two computers
/// are in this process, the one it sends to and the neighbour that one passes each message on to.
/// `cargo test --release -p radio-link --test hostile_gossip -- --ignored --nocapture pours`.
#[test]
#[ignore]
fn a_member_that_pours_measured() {
    for length in [TOPIC_MESSAGE_MAX - 100, 8] {
        let it = Flooded::new();
        let (began, before) = (Instant::now(), memory());
        let member = it.elsewhere.handle.block_on(Pourer::new(
            it.wren.clone(),
            it.fleet.id(),
            it.garden.at(),
            length,
            Pours::OnOne,
        ));
        for _ in 0..12 {
            std::thread::sleep(Duration::from_secs(10));
            eprintln!(
                "{length} bytes each, after {:?}: {} KiB got through, memory {} KiB more",
                began.elapsed(),
                member.sent() >> 10,
                memory().saturating_sub(before)
            );
        }
    }
}

/// How often this computer dials a member that closes each connection as one it needs no more.
#[test]
#[ignore]
fn a_member_that_closes_every_connection_measured() {
    let fleet = Fleet::new();
    let [wren, own] = [(); 2].map(|()| SecretKey::generate());
    let elsewhere = Elsewhere::new();
    let (addr, closed) = elsewhere.handle.block_on(closing_each(wren.clone()));
    let garden = Computer::new(
        &fleet,
        own,
        "garden",
        &[(&wren, "wren", Some(addr))],
        Limits::default(),
    );
    for _ in 0..6 {
        std::thread::sleep(Duration::from_secs(5));
        eprintln!(
            "dialed {}, closed {}",
            garden.node.link().topic_dials(),
            closed.load(Ordering::SeqCst)
        );
    }
}
