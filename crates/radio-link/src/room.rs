use crate::{EndpointId, wire::RoomPost};
use std::{sync::Arc, time::Duration};

pub struct Incoming<'a> {
    pub from: EndpointId,
    /// The sender's member name from admission, never from the frame.
    pub from_name: &'a str,
    /// The personal link's network id.
    pub network: &'a str,
    pub post: &'a RoomPost,
}

pub trait RoomHome: Send + Sync + 'static {
    /// Numbers an accepted post and answers its seq, or a refusal phrase from wire.rs.
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str>;
}

pub(crate) async fn deliver(
    home: Arc<dyn RoomHome>,
    from: EndpointId,
    from_name: String,
    network: String,
    post: RoomPost,
    shared: Arc<crate::admit::Shared>,
    wait: Duration,
) -> Result<u64, &'static str> {
    let permit = shared
        .room_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| crate::wire::ROOM_STORE)?;
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        home.post(&Incoming {
            from,
            from_name: &from_name,
            network: &network,
            post: &post,
        })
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

    impl RoomHome for BlockedHome {
        fn post(&self, _incoming: &Incoming<'_>) -> Result<u64, &'static str> {
            self.started.fetch_add(1, Ordering::SeqCst);
            let mut released = self.released.lock().unwrap();
            while !*released {
                released = self.ready.wait(released).unwrap();
            }
            self.completed.fetch_add(1, Ordering::SeqCst);
            Ok(7)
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
        };
        let request = || {
            deliver(
                home.clone(),
                from,
                "member".into(),
                "a".repeat(64),
                post.clone(),
                shared.clone(),
                Duration::from_millis(100),
            )
        };

        for expected in 1..=4 {
            let worker = tokio::spawn(request());
            wait_for_count(&home.started, expected).await;
            assert_eq!(worker.await.unwrap(), Err(crate::wire::ROOM_STORE));
        }
        assert_eq!(home.completed.load(Ordering::SeqCst), 0);
        assert_eq!(request().await, Err(crate::wire::ROOM_STORE));
        assert_eq!(
            home.started.load(Ordering::SeqCst),
            4,
            "timed-out callbacks must retain room-work capacity"
        );

        home.release();
        wait_for_count(&home.completed, 4).await;
        let seq = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match request().await {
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
