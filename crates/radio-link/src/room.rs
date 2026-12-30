use crate::{
    EndpointId,
    wire::{Proof, RoomPost},
};
use std::{sync::Arc, time::Duration};

pub struct Incoming<'a> {
    pub from: EndpointId,
    /// The sender's member name from admission, never from the frame.
    pub from_name: &'a str,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub post: &'a RoomPost,
}

pub struct IncomingStatus<'a> {
    pub from: EndpointId,
    /// The sender's member name from admission, never from the frame.
    pub from_name: &'a str,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub edit: &'a crate::wire::RoomStatusEdit,
}

pub trait RoomHome: Send + Sync + 'static {
    /// Numbers an accepted post and answers its seq, or a refusal phrase from wire.rs.
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str>;
    /// Applies an accepted status edit and answers its event's seq, none for a clear that found
    /// no line, or a refusal phrase from wire.rs.
    fn status(&self, incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str>;
}

/// What a member's cache holds of a pushed room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cached {
    /// The last message held.
    pub through: u64,
    /// The number of participants held; none on a personal link.
    pub participants: Option<u64>,
}

pub struct IncomingPush<'a> {
    pub from: EndpointId,
    /// The home's name from admission, never from the frame.
    pub from_name: &'a str,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub push: &'a crate::wire::RoomPush,
}

pub struct IncomingCheck<'a> {
    /// The asker's key, from the admitted link.
    pub from: EndpointId,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub check: &'a crate::wire::RoomCheck,
}

pub struct IncomingSecret<'a> {
    /// The room home's key, from the admitted link.
    pub from: EndpointId,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub secret: &'a crate::wire::RoomSecret,
}

pub struct IncomingLifted<'a> {
    /// The room home's key, from the admitted link.
    pub from: EndpointId,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub message: &'a crate::wire::LiftedMessage,
}

pub struct IncomingModeration<'a> {
    /// The room home's key, from the admitted link.
    pub from: EndpointId,
    /// The id of the network the link serves, from admission.
    pub network: &'a str,
    pub moderation: &'a crate::wire::SharedModeration,
}

pub trait RoomCache: Send + Sync + 'static {
    /// Answers this computer's proof, or a refusal phrase from wire.rs.
    fn check(&self, _incoming: &IncomingCheck<'_>) -> Result<Proof, &'static str> {
        Err(crate::wire::NO_ROOM)
    }

    fn push(&self, incoming: &IncomingPush<'_>) -> Result<Cached, &'static str>;

    fn lifted(&self, _incoming: &IncomingLifted<'_>) -> Result<(), &'static str> {
        Err(crate::wire::NO_ROOM)
    }

    /// Keeps a room's secret from its home, or answers a refusal phrase from wire.rs.
    fn secret(&self, _incoming: &IncomingSecret<'_>) -> Result<(), &'static str> {
        Err(crate::wire::NO_ROOM)
    }

    /// Keeps what the moderators of a shared room's own network did there, handed over by its home, or
    /// answers a refusal phrase from wire.rs: `NOT_KEPT` when one signer isn't known here as a moderator.
    fn moderation(&self, _incoming: &IncomingModeration<'_>) -> Result<(), &'static str> {
        Err(crate::wire::NO_ROOM)
    }
}

pub(crate) async fn deliver<T: Send + 'static>(
    shared: Arc<crate::admit::Shared>,
    wait: Duration,
    work: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
) -> Result<T, &'static str> {
    let permit = shared
        .room_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| crate::wire::ROOM_STORE)?;
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    });
    match tokio::time::timeout(wait, worker).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) | Err(_) => Err(crate::wire::ROOM_STORE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default)]
    struct BlockedHome {
        released: Mutex<bool>,
        ready: Condvar,
        started: AtomicUsize,
        completed: AtomicUsize,
    }

    impl BlockedHome {
        fn release(&self) {
            *self.released.lock().unwrap() = true;
            self.ready.notify_all();
        }
    }

    impl BlockedHome {
        fn wait(&self) -> Result<u64, &'static str> {
            self.started.fetch_add(1, Ordering::SeqCst);
            let mut released = self.released.lock().unwrap();
            while !*released {
                released = self.ready.wait(released).unwrap();
            }
            self.completed.fetch_add(1, Ordering::SeqCst);
            Ok(7)
        }
    }

    impl RoomHome for BlockedHome {
        fn post(&self, _incoming: &Incoming<'_>) -> Result<u64, &'static str> {
            self.wait()
        }

        fn status(&self, _incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
            self.wait().map(Some)
        }
    }

    impl RoomCache for BlockedHome {
        fn push(&self, _incoming: &IncomingPush<'_>) -> Result<Cached, &'static str> {
            self.wait().map(|through| Cached {
                through,
                participants: None,
            })
        }
    }

    struct ReleaseOnDrop(Arc<BlockedHome>);

    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            self.0.release();
        }
    }

    async fn wait_for_count(count: &AtomicUsize, expected: usize) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while count.load(Ordering::SeqCst) < expected {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("room callback did not reach the expected count");
    }

    #[tokio::test]
    async fn room_work_stays_bounded_after_timeouts() {
        let home = Arc::new(BlockedHome::default());
        let _release = ReleaseOnDrop(home.clone());
        let shared = Arc::new(crate::admit::Shared::default());
        let from = iroh::SecretKey::generate().public();
        let post = RoomPost {
            room: "shared-room".into(),
            id: "a".repeat(32),
            author_kind: "helper".into(),
            author: "member".into(),
            body: "a post".into(),
            sent: 1,
            at: 1,
            quote: None,
        };
        let request = |cache: bool| {
            let home = home.clone();
            let post = post.clone();
            deliver(shared.clone(), Duration::from_millis(100), move || {
                if cache {
                    home.push(&IncomingPush {
                        from,
                        from_name: "member",
                        network: &"a".repeat(64),
                        push: &crate::wire::RoomPush {
                            room: post.room.clone(),
                            title: "A shared room".into(),
                            created: 1,
                            after: 0,
                            from_start: true,
                            messages: vec![crate::wire::PushedMessage {
                                seq: 1,
                                kind: "post".into(),
                                author_host: "member".into(),
                                author_kind: post.author_kind.clone(),
                                author: post.author.clone(),
                                body: post.body.clone(),
                                sent_at: 1,
                                delivered_at: None,
                                quote: None,
                            }],
                            status: vec![],
                            at: 1,
                            participants: None,
                            shared: None,
                        },
                    })
                    .map(|held| held.through)
                } else {
                    home.post(&Incoming {
                        from,
                        from_name: "member",
                        network: &"a".repeat(64),
                        post: &post,
                    })
                }
            })
        };

        for expected in 1..=4 {
            let worker = tokio::spawn(request(expected % 2 == 0));
            wait_for_count(&home.started, expected).await;
            assert_eq!(worker.await.unwrap(), Err(crate::wire::ROOM_STORE));
        }
        assert_eq!(home.completed.load(Ordering::SeqCst), 0);
        assert_eq!(request(true).await, Err(crate::wire::ROOM_STORE));
        assert_eq!(
            home.started.load(Ordering::SeqCst),
            4,
            "timed-out callbacks must retain room-work capacity"
        );

        home.release();
        wait_for_count(&home.completed, 4).await;
        let seq = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match request(true).await {
                    Ok(seq) => break seq,
                    Err(crate::wire::ROOM_STORE) => tokio::task::yield_now().await,
                    Err(reason) => panic!("unexpected room refusal: {reason}"),
                }
            }
        })
        .await
        .expect("room-work capacity was not returned after callbacks completed");
        assert_eq!(seq, 7);
    }
}
