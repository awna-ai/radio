#![cfg(feature = "relay")]
//! A relay carries what a network's computers say to each other, and anybody may run one. Whatever
//! it does, a message arrives once, as it was said and as from who said it, or not at all.
mod common;

use common::{
    SHA, bounded,
    hostile_relay::{Harm, HostileRelay},
};
use radio_link::{
    EndpointId, SecretKey,
    admit::{Admission, Limits, Standing},
    endpoint::NetworkRelays,
    handler::NoHandlers,
    link::{Link, Local, Together},
    room::{Incoming, IncomingStatus, RoomHome},
    wire::RoomPost,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The computers of one network, each accepted by the others.
struct Members(String, Vec<EndpointId>);

impl Admission for Members {
    fn standing(&self, key: &EndpointId) -> Standing {
        if self.1.contains(key) {
            Standing::Accepted
        } else {
            Standing::Unknown
        }
    }
    fn join_open(&self) -> bool {
        false
    }
    fn fleet(&self) -> Option<String> {
        Some(self.0.clone())
    }
    fn name(&self, key: &EndpointId) -> Option<String> {
        self.1
            .contains(key)
            .then(|| radio_link::wire::short_name(&key.to_string()))
    }
}

/// A room's home that keeps each message it is given, with the key it came from.
#[derive(Default)]
struct Home(Mutex<Vec<(EndpointId, RoomPost)>>);

impl RoomHome for Home {
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str> {
        let mut kept = self.0.lock().unwrap();
        kept.push((incoming.from, incoming.post.clone()));
        Ok(kept.len() as u64)
    }
    fn status(&self, _: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
        Ok(None)
    }
}

struct Network {
    relay: HostileRelay,
    home: Arc<Home>,
    founder: Link,
    member: Link,
    /// Accepted too, and nowhere near.
    third: EndpointId,
    /// Each message in the order it was said, and whether it was answered.
    said: Vec<(RoomPost, bool)>,
}

const BODY: &str = "Sorrel comes back in spring";

impl Network {
    async fn new() -> Self {
        let relay = HostileRelay::new().await;
        let id = radio_link::fleet::new_network_id().unwrap();
        let keys = [(); 3].map(|()| SecretKey::generate());
        let members = keys.iter().map(SecretKey::public).collect::<Vec<_>>();
        let third = members[2];
        let members = Arc::new(Members(id.clone(), members));
        let home = Arc::new(Home::default());
        let [founder, member, _] = keys;
        let bind = |key: SecretKey, rooms: Option<Arc<dyn RoomHome>>| {
            bounded(Link::bind_network(
                key,
                NetworkRelays::new(&[relay.url().into()], &[]).unwrap(),
                None,
                members.clone(),
                Limits {
                    dial: Duration::from_secs(5),
                    frame: Duration::from_secs(4),
                    ..Limits::default()
                },
                Local {
                    rooms,
                    room_cache: None,
                    rooms_only: false,
                    shared: Arc::default(),
                    deliveries: None,
                    name: "garden".into(),
                    sha: SHA.into(),
                    clients: None,
                },
                Arc::new(NoHandlers),
                Arc::new(Together::new(id.clone(), true)),
            ))
        };
        let founder = bind(founder, Some(home.clone())).await.unwrap();
        let member = bind(member, None).await.unwrap();
        for link in [&founder, &member] {
            let (sender, mut events) = tokio::sync::mpsc::channel(64);
            link.serve(sender);
            tokio::spawn(async move { while events.recv().await.is_some() {} });
        }
        Self {
            relay,
            home,
            founder,
            member,
            third,
            said: vec![],
        }
    }

    /// A message no other is like.
    fn message(&self) -> RoomPost {
        let mut id = [0; 16];
        getrandom::fill(&mut id).unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = now.as_millis() as u64;
        RoomPost {
            room: "garden".into(),
            id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
            author_kind: "helper".into(),
            author: "wren".into(),
            body: format!("{BODY}, {id:?}"),
            sent: now,
            at: now,
            quote: None,
        }
    }

    async fn dial(&self) -> radio_link::link::Peer {
        bounded(async {
            loop {
                if let Ok(peer) = self.member.dial(self.founder.id(), &[]).await {
                    break peer;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
    }

    /// Says `count` messages on a new connection, and tells how many were answered.
    async fn says(&mut self, count: usize) -> usize {
        let mut peer = self.dial().await;
        let mut answered = 0;
        for _ in 0..count {
            let message = self.message();
            let kept = bounded(peer.send_room_post(&message)).await;
            if let Ok(seq) = kept {
                assert_eq!(seq, self.home.0.lock().unwrap().len() as u64);
                answered += 1;
            } else {
                // Else it could still arrive, after the next one.
                peer.connection().close(0u32.into(), &[]);
                peer = self.dial().await;
            }
            self.said.push((message, kept.is_ok()));
        }
        answered
    }

    /// The home has what was said, each once, in order and from the member, and nothing else. Only
    /// a message that was not answered may be missing.
    #[track_caller]
    fn nothing_but_what_was_said(&self) {
        let kept = self.home.0.lock().unwrap();
        let there = |message: &RoomPost| kept.iter().any(|(_, one)| one == message);
        let expected = self
            .said
            .iter()
            .filter(|(message, answered)| *answered || there(message))
            .map(|(message, _)| (self.member.id(), message.clone()))
            .collect::<Vec<_>>();
        assert_eq!(*kept, expected);
    }

    async fn close(self) {
        bounded(self.member.close()).await;
        bounded(self.founder.close()).await;
    }
}

#[tokio::test]
async fn a_message_arrives_once_and_as_it_was_said_or_not_at_all() {
    let mut network = Network::new().await;
    assert_eq!(network.says(1).await, 1);
    for harm in [
        Harm::LosesAFifth,
        Harm::Holds(Duration::from_millis(40)),
        Harm::Repeats,
        Harm::Swaps,
        Harm::AltersAFifth,
    ] {
        network.relay.does(harm);
        assert!(network.says(6).await > 0, "{harm:?}");
        assert!(network.relay.harmed() > 0, "{harm:?}");
        network.nothing_but_what_was_said();
    }
    // All of it went through the relay, which could read none of it.
    assert!(!network.relay.read(BODY.as_bytes()));
    network.close().await;
}

#[tokio::test]
async fn a_relay_that_passes_nothing_on_stops_a_message_and_not_the_next_one() {
    let mut network = Network::new().await;
    let peer = network.dial().await;
    network.relay.does(Harm::LosesAll);
    let lost = network.message();
    assert!(bounded(peer.send_room_post(&lost)).await.is_err());
    assert!(network.relay.harmed() > 0);
    network.nothing_but_what_was_said();
    peer.connection().close(0u32.into(), &[]);
    network.relay.does(Harm::None);
    assert_eq!(network.says(2).await, 2);
    network.nothing_but_what_was_said();
    network.close().await;
}

#[tokio::test]
async fn what_a_relay_says_again_or_makes_up_is_nobodys_message() {
    let mut network = Network::new().await;
    assert_eq!(network.says(3).await, 3);
    assert!(network.relay.says_all_again() > 0);
    let made_up = serde_json::to_vec(&serde_json::json!({
        "type": "room", "post": network.message()
    }))
    .unwrap();
    for from in [network.member.id(), network.third] {
        network.relay.makes_up(from, &made_up);
        network.relay.makes_up(from, &[]);
    }
    // These come after all of that on the same way, so it was heard by now.
    assert_eq!(network.says(3).await, 3);
    network.nothing_but_what_was_said();
    network.close().await;
}

#[tokio::test]
async fn a_message_is_never_from_who_a_relay_says_it_is_from() {
    let mut network = Network::new().await;
    network.relay.does(Harm::SaysAFifthFrom(network.third));
    assert!(network.says(12).await > 0);
    assert!(network.relay.harmed() > 0);
    network.nothing_but_what_was_said();
    network.close().await;
}
