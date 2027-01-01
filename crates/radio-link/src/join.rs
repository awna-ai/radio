use std::sync::Mutex;

use iroh::endpoint::{Connection, ConnectionError};
use tokio::time::{Instant, timeout, timeout_at};

use crate::{
    SecretKey,
    code::{JoinCode, NetworkCode},
    computer_record::ComputerRecord,
    fleet_db::{Applied, Computer, FleetDb, Recipient},
    frame::{self, CONTROL_CAP, RECORD_CAP},
    link::{Link, REFUSED},
    membership::{self, JoinAnswer, JoinAssembly, JoinChunk, NetworkJoinAnswer, SignedRecord},
    participant::{NameRecord, Record},
    wire::{JoinMore, JoinRequest},
};

/// The longest a leaving computer keeps its topic open to drain the broadcast.
pub const LEAVE_DRAIN: std::time::Duration = std::time::Duration::from_secs(2);

const READ: &str = "fleet.db could not be read";
const UNANSWERED: &str = "the computer did not answer";
const ASK_REFUSED: &str = "the join was refused";

pub async fn join(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    code: &JoinCode,
    now: f64,
) -> Result<(), &'static str> {
    if key.public() != link.id() {
        return Err("the key is not this link's");
    }
    if db.lock().map_err(|_| READ)?.fleet()?.is_some() {
        return Err("already in a fleet");
    }
    if code.hints.direct.is_empty() {
        return Err("the join code has no address to dial");
    }
    let connection = link.dial_join(code.inviter, &code.hints.direct).await?;
    let result = timeout(link.limits().frame, async {
        let (mut send, mut recv) = connection.open_bi().await.map_err(|_| UNANSWERED)?;
        frame::write(
            &mut send,
            &JoinRequest {
                code: code.encode(),
                consent: crate::membership::consent(
                    key,
                    &code.fleet,
                    &code.inviter.to_string(),
                    link.name(),
                    &link.addrs(),
                ),
                name: link.name().into(),
                addrs: link.addrs(),
                chosen: None,
            },
            CONTROL_CAP,
        )
        .await?;
        send.finish().map_err(|_| UNANSWERED)?;
        let answer = frame::read::<JoinAnswer, _>(&mut recv, RECORD_CAP).await?;
        let mut assembly = JoinAssembly::new(answer)?;
        for chunk in 1..=assembly.left() {
            let (mut send, mut recv) = connection.open_bi().await.map_err(|_| UNANSWERED)?;
            frame::write(&mut send, &JoinMore { chunk }, CONTROL_CAP).await?;
            send.finish().map_err(|_| UNANSWERED)?;
            let chunk = frame::read::<JoinChunk, _>(&mut recv, RECORD_CAP).await?;
            assembly.push(chunk)?;
        }
        assembly.finish()
    })
    .await;
    let answer = match result {
        Ok(Ok(answer)) => Ok(answer),
        _ => match connection.close_reason() {
            Some(ConnectionError::ApplicationClosed(close))
                if close.error_code == REFUSED.into() =>
            {
                Err("the join was refused")
            }
            _ => Err(UNANSWERED),
        },
    };
    connection.close(0u32.into(), &[]);
    let mut answer = answer?;
    answer
        .records
        .retain(|record| link.accepts_sections(record));
    db.lock()
        .map_err(|_| READ)?
        .joined(&link.id(), code, &answer, now)?;
    let _ = link.sync_topic().await;
    Ok(())
}

/// Has a shared computer say in its own record that it is one. The new record; the catch-up brings it
/// to the network's other computers.
pub(crate) fn say_shared(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    now: f64,
) -> Option<ComputerRecord> {
    if !link.rooms_only() {
        return None;
    }
    let signed = db.lock().ok()?.sign_shared(key, link.name(), now);
    signed.ok()?
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkJoin {
    Waiting,
    Joined,
}

/// A network join answer, before any local membership is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkAsk {
    Waiting,
    Admitted(Box<JoinAnswer>),
}

pub async fn join_network(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    code: &NetworkCode,
    dial: &[std::net::SocketAddr],
    chosen: Option<&NameRecord>,
    now: f64,
) -> Result<NetworkJoin, &'static str> {
    if key.public() != link.id() {
        return Err("the key is not this link's");
    }
    if db.lock().map_err(|_| READ)?.fleet()?.is_some() {
        return Err("already in a fleet");
    }
    if dial.is_empty() {
        return Err("the join code has no address to dial");
    }
    match ask_network(link, key, code, dial, chosen).await? {
        NetworkAsk::Waiting => Ok(NetworkJoin::Waiting),
        NetworkAsk::Admitted(view) => {
            let mut db = db.lock().map_err(|_| READ)?;
            db.joined_network(&link.id(), code, &view, now)?;
            if let Some(chosen) = chosen {
                db.apply_participant(&Record::Name(chosen.clone()), &link.id())?;
            }
            Ok(NetworkJoin::Joined)
        }
    }
}

/// Exchanges a join request without writing any local membership state. A Radio before link minor 19
/// refuses one with a name, in the words it refuses any, so a refused one is sent again without it:
/// the one who lets this computer in then sees its fingerprint alone.
pub async fn ask_network(
    link: &Link,
    key: &SecretKey,
    code: &NetworkCode,
    dial: &[std::net::SocketAddr],
    chosen: Option<&NameRecord>,
) -> Result<NetworkAsk, &'static str> {
    if key.public() != link.id() {
        return Err("the key is not this link's");
    }
    match ask_once(link, key, code, dial, chosen).await {
        Err(ASK_REFUSED) if chosen.is_some() => ask_once(link, key, code, dial, None).await,
        answer => answer,
    }
}

async fn ask_once(
    link: &Link,
    key: &SecretKey,
    code: &NetworkCode,
    dial: &[std::net::SocketAddr],
    chosen: Option<&NameRecord>,
) -> Result<NetworkAsk, &'static str> {
    let connection = link.dial_join(code.inviter, dial).await?;
    let result = timeout(link.limits().frame, async {
        let (mut send, mut recv) = connection.open_bi().await.map_err(|_| UNANSWERED)?;
        frame::write(
            &mut send,
            &JoinRequest {
                code: code.encode(),
                consent: crate::membership::consent(
                    key,
                    &code.network,
                    &code.inviter.to_string(),
                    link.name(),
                    &[],
                ),
                name: link.name().into(),
                addrs: vec![],
                chosen: chosen.cloned(),
            },
            CONTROL_CAP,
        )
        .await?;
        send.finish().map_err(|_| UNANSWERED)?;
        frame::read::<NetworkJoinAnswer, _>(&mut recv, RECORD_CAP).await
    })
    .await;
    let answer = match result {
        Ok(Ok(answer)) => Ok(answer),
        _ => match connection.close_reason() {
            Some(ConnectionError::ApplicationClosed(close))
                if close.error_code == REFUSED.into() =>
            {
                Err(ASK_REFUSED)
            }
            _ => Err(UNANSWERED),
        },
    };
    connection.close(0u32.into(), &[]);
    match answer? {
        NetworkJoinAnswer::Waiting => Ok(NetworkAsk::Waiting),
        NetworkJoinAnswer::Admitted { view } => Ok(NetworkAsk::Admitted(Box::new(view))),
    }
}

pub fn admit_accept(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    target: &str,
    now: f64,
) -> Result<(Computer, SignedRecord), &'static str> {
    if key.public() != link.id() {
        return Err("the key is not this link's");
    }
    let accepted = {
        let mut db = db.lock().map_err(|_| READ)?;
        let accepted = db.admit_accept(key, target, now)?;
        link.refresh_together(&db);
        accepted
    };
    link.refresh_addresses(db);
    Ok(accepted)
}

enum Answer {
    Personal(JoinAnswer),
    Network(NetworkJoinAnswer),
}

pub async fn answer(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    connection: Connection,
    now: f64,
) -> Result<Option<SignedRecord>, &'static str> {
    if key.public() != link.id() {
        return Err("the key is not this link's");
    }
    let deadline = Instant::now() + link.limits().frame;
    let result = timeout_at(deadline, async {
        let (send, mut recv) = connection.accept_bi().await.map_err(|_| UNANSWERED)?;
        let request: JoinRequest = frame::read(&mut recv, CONTROL_CAP).await?;
        if request.code.starts_with("rn1.") {
            let code = NetworkCode::parse(&request.code)?;
            let newcomer = connection.remote_id();
            let mut db = db.lock().map_err(|_| READ)?;
            let answer = db.admit_network(
                key,
                &code,
                &newcomer,
                &request.name,
                &request.addrs,
                &request.consent,
                now,
            )?;
            if let Some(chosen) = &request.chosen {
                db.keep_join_name(&newcomer, chosen)?;
            }
            return Ok((send, Answer::Network(answer), None));
        }
        if request.chosen.is_some() {
            return Err("a personal network's computers go by their own names");
        }
        let code = JoinCode::parse(&request.code)?;
        let (answer, introduction) = db.lock().map_err(|_| READ)?.admit(
            key,
            link.name(),
            &link.addrs(),
            &code,
            &connection.remote_id(),
            &request.name,
            &request.addrs,
            &request.consent,
            now,
        )?;
        Ok((send, Answer::Personal(answer), introduction))
    })
    .await
    .unwrap_or(Err(UNANSWERED));
    let (mut send, answer, introduction) = match result {
        Ok(admitted) => admitted,
        Err(error) => {
            connection.close(REFUSED.into(), &[]);
            return Err(error);
        }
    };
    link.refresh_addresses(db);
    let network = matches!(&answer, Answer::Network(_));
    let _ = timeout_at(deadline, async {
        let chunks = match answer {
            Answer::Personal(answer) => {
                let (first, chunks) = membership::split_join(answer);
                frame::write(&mut send, &first, RECORD_CAP).await?;
                chunks
            }
            Answer::Network(answer) => {
                frame::write(&mut send, &answer, RECORD_CAP).await?;
                Vec::new()
            }
        };
        send.finish().map_err(|_| UNANSWERED)?;
        if chunks.is_empty() {
            let _ = send.stopped().await;
        }
        for (i, chunk) in (1..).zip(chunks) {
            let (mut send, mut recv) = connection.accept_bi().await.map_err(|_| UNANSWERED)?;
            let request: JoinMore = frame::read(&mut recv, CONTROL_CAP).await?;
            if request.chunk != i {
                break;
            }
            frame::write(&mut send, &chunk, RECORD_CAP).await?;
            send.finish().map_err(|_| UNANSWERED)?;
            let _ = send.stopped().await;
        }
        Ok::<(), &'static str>(())
    })
    .await;
    if network {
        return Ok(None);
    }
    let _ = link.sync_topic().await;
    Ok(introduction)
}

pub async fn deliver(link: &Link, record: &SignedRecord, to: &[Recipient]) -> usize {
    let mut delivered = 0;
    for (key, addrs) in to {
        if let Ok(peer) = link.peer(*key, addrs).await
            && peer.send_record(record).await.is_ok()
        {
            delivered += 1;
        }
    }
    delivered
}

pub fn apply(
    link: &Link,
    db: &Mutex<FleetDb>,
    record: &SignedRecord,
    now: f64,
) -> Result<Applied, &'static str> {
    apply_from(link, db, record, now, None)
}

/// Must run inside a Tokio runtime because it can spawn the deferred close.
pub fn apply_arrived(
    link: &Link,
    db: &Mutex<FleetDb>,
    record: &SignedRecord,
    now: f64,
    arrival: &Connection,
) -> Result<Applied, &'static str> {
    apply_from(link, db, record, now, Some(arrival))
}

fn apply_from(
    link: &Link,
    db: &Mutex<FleetDb>,
    record: &SignedRecord,
    now: f64,
    arrival: Option<&Connection>,
) -> Result<Applied, &'static str> {
    let applied = {
        let mut db = db.lock().map_err(|_| READ)?;
        let applied = db.apply(&link.id(), link.name(), record, now)?;
        link.refresh_together(&db);
        applied
    };
    effects_from(link, db, &applied, arrival);
    Ok(applied)
}

pub(crate) fn effects(link: &Link, db: &Mutex<FleetDb>, applied: &Applied) {
    effects_from(link, db, applied, None);
}

fn effects_from(link: &Link, db: &Mutex<FleetDb>, applied: &Applied, arrival: Option<&Connection>) {
    link.refresh_together_from(db);
    match applied {
        Applied::Removed(key) => match arrival {
            Some(arrival) if arrival.remote_id() == *key => link.close_key_after(key, arrival),
            _ => link.close_key(key),
        },
        Applied::LeftFleet => match arrival {
            Some(arrival) => link.close_all_after(arrival),
            None => link.close_all(),
        },
        _ => {}
    }
    if *applied != Applied::LeftFleet {
        link.refresh_addresses(db);
    }
}

/// The effects of a catch-up reply's changes, with the accepted computers read again once. False
/// when one of them took this computer out.
pub(crate) fn caught_up(link: &Link, db: &Mutex<FleetDb>, applied: &[Applied]) -> bool {
    for applied in applied {
        match applied {
            Applied::Removed(key) => link.close_key(key),
            Applied::LeftFleet => {
                link.close_all();
                return false;
            }
            _ => {}
        }
    }
    link.refresh_addresses(db);
    true
}

pub fn block(link: &Link, db: &Mutex<FleetDb>, target: &str) -> Result<Computer, &'static str> {
    let computer = {
        let mut db = db.lock().map_err(|_| READ)?;
        let computer = db.block(target)?;
        link.refresh_together(&db);
        computer
    };
    let key = crate::fleet::public_key(&computer.key).ok_or(READ)?;
    link.close_key(&key);
    link.refresh_addresses(db);
    Ok(computer)
}

pub fn refuse_join(
    link: &Link,
    db: &Mutex<FleetDb>,
    target: &str,
) -> Result<Computer, &'static str> {
    let computer = db.lock().map_err(|_| READ)?.refuse_join(target)?;
    let key = crate::fleet::public_key(&computer.key).ok_or(READ)?;
    link.close_key(&key);
    link.refresh_addresses(db);
    Ok(computer)
}

pub async fn remove(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    target: &str,
    now: f64,
) -> Result<usize, &'static str> {
    let computer = db.lock().map_err(|_| READ)?.removable(&link.id(), target)?;
    let subject = crate::fleet::public_key(&computer.key).ok_or(READ)?;
    let peer = if computer.addrs.is_empty() {
        None
    } else {
        link.peer(subject, &computer.addrs).await.ok()
    };
    let (record, to) = {
        let mut db = db.lock().map_err(|_| READ)?;
        let (record, _) = db.remove(key, &computer.key, now)?;
        link.refresh_together(&db);
        let to = db.recipients(&subject)?;
        (record, to)
    };
    link.refresh_addresses(db);
    let delivered = match peer {
        Some(peer) => usize::from(peer.send_record(&record).await.is_ok()),
        None => 0,
    };
    let delivered = delivered + deliver(link, &record, &to).await;
    link.close_key(&subject);
    let _ = link
        .broadcast(&crate::topic::TopicMessage::Record(record))
        .await;
    Ok(delivered)
}

pub async fn leave(
    link: &Link,
    key: &SecretKey,
    db: &Mutex<FleetDb>,
    now: f64,
) -> Result<usize, &'static str> {
    let (record, to) = {
        let mut db = db.lock().map_err(|_| READ)?;
        let left = db.leave(key, now)?;
        link.refresh_together(&db);
        left
    };
    let delivered = deliver(link, &record, &to).await;
    let _ = link
        .broadcast(&crate::topic::TopicMessage::Record(record))
        .await;
    if !link.topic_neighbors().is_empty() {
        tokio::time::sleep(LEAVE_DRAIN).await;
    }
    db.lock().map_err(|_| READ)?.forget()?;
    link.close_all();
    Ok(delivered)
}

/// Whether the announced record is held afterwards. If needed, tries the announcing
/// computer, then other accepted computers, at most three in all.
/// Gossip neighbours are not tried first; the source order stays the same.
pub async fn fetch(link: &Link, db: &Mutex<FleetDb>, key: &crate::EndpointId) -> bool {
    let recipients = {
        let Ok(db) = db.lock() else { return false };
        let Ok(Some(announcement)) = db.announcement(key) else {
            return false;
        };
        if let Ok(Some(record)) = db.computer_record(key)
            && record.body.version >= announcement.version
        {
            return announcement.matches(&record);
        }
        let Ok(Some(_)) = db.fetch_wanted(key) else {
            return false;
        };
        let Ok(recipients) = (if link.reaches_network() {
            db.network_peers(&link.id())
        } else {
            db.recipients(&link.id())
        }) else {
            return false;
        };
        recipients
    };
    let sources = recipients
        .iter()
        .filter(|(id, _)| id == key)
        .chain(recipients.iter().filter(|(id, _)| id != key));
    for (id, addrs) in sources.take(3) {
        if let Ok(peer) = link.peer_without_fetch(*id, addrs).await
            && let Ok(record) = peer.fetch(key).await
        {
            let applied = db.lock().is_ok_and(|mut db| {
                link.refresh_together(&db);
                link.accepts_sections(&record) && db.apply_fetched(&link.id(), &record).is_ok()
            });
            if applied {
                link.refresh_addresses(db);
                return true;
            }
        }
    }
    false
}

pub fn apply_computer(
    link: &Link,
    db: &Mutex<FleetDb>,
    record: &ComputerRecord,
) -> Result<(), &'static str> {
    {
        let mut db = db.lock().map_err(|_| READ)?;
        link.refresh_together(&db);
        if !link.accepts_sections(record) {
            return Err(if link.rooms_only() {
                "rooms_only"
            } else {
                "not_together"
            });
        }
        db.apply_computer(&link.id(), record)?;
        link.refresh_together(&db);
    }
    link.refresh_addresses(db);
    Ok(())
}
