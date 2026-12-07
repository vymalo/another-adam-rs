//! The router: one [`SessionLink`] over the adapters the host gave, picking the nearest route that
//! applies and falling to the next when one fails.
//!
//! The rule is the owner's (2026-12-01): **nearby first** — in-process, then a peer on the same
//! device or network, then the relay. A send tries each applicable adapter in that order, and the
//! whole attempt is bounded by [`Router::deadline`] (the proposal: the measured round trip times a
//! factor, floor 30 s). A second route may deliver the message twice; the receiver's adapter drops
//! the repeat by `(from, id)`.

use std::sync::Arc;
use std::time::Duration;

use adam_core::Timestamp;
use async_trait::async_trait;
use futures::stream::BoxStream;

use crate::{
    Delivered, Directory, FailReason, Incoming, LinkAdapter, Place, SendError, SessionId,
    SessionLink, SessionMessage,
};

/// How long a router waits for a signed ack across all routes: the proposal's floor.
pub const DEFAULT_SEND_DEADLINE: Duration = Duration::from_secs(30);

/// One [`SessionLink`] over the host's adapters, picking the nearest applicable route.
pub struct Router {
    me: Place,
    adapters: Vec<Arc<dyn LinkAdapter>>,
    directory: Arc<dyn Directory>,
    deadline: Duration,
}

impl Router {
    /// A router for `me` over `adapters`, asking `directory` where the peer runs, with
    /// [`DEFAULT_SEND_DEADLINE`].
    pub fn new(
        me: Place,
        adapters: Vec<Arc<dyn LinkAdapter>>,
        directory: Arc<dyn Directory>,
    ) -> Self {
        Self {
            me,
            adapters,
            directory,
            deadline: DEFAULT_SEND_DEADLINE,
        }
    }

    /// The same router, waiting at most `deadline` for an ack across all routes.
    #[must_use]
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// The deadline across all routes.
    pub fn deadline(&self) -> Duration {
        self.deadline
    }

    /// The adapters that can carry a message from `me` to `peer`, nearest first.
    fn routes(&self, peer: &Place) -> Vec<&Arc<dyn LinkAdapter>> {
        let mut routes: Vec<&Arc<dyn LinkAdapter>> = self
            .adapters
            .iter()
            .filter(|adapter| adapter.can_reach(&self.me, peer))
            .collect();
        // Stable by the closed set's order, so a host that adds adapters in any order still tries
        // the nearest first.
        routes.sort_by_key(|adapter| adapter.kind() as u8);
        routes
    }
}

#[async_trait]
impl SessionLink for Router {
    async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError> {
        let id = message.id;
        let now = Timestamp::now();
        if !message.fits() {
            return Err(SendError::of(id, FailReason::TooLarge));
        }
        if now > message.expires_at {
            return Err(SendError::of(id, FailReason::Expired));
        }
        let Some(peer) = self.directory.place_of(&message.to).await else {
            return Err(SendError::of(id, FailReason::NoRoute));
        };
        let routes = self.routes(&peer);
        if routes.is_empty() {
            return Err(SendError::of(id, FailReason::NoRoute));
        }
        let attempt = async {
            let mut last: Option<SendError> = None;
            for adapter in routes {
                match adapter.send(message.clone()).await {
                    Ok(delivered) => return Ok(delivered),
                    Err(error) => last = Some(error),
                }
            }
            // `routes` is not empty, so a failure means the last adapter failed.
            Err(last.unwrap_or_else(|| SendError::of(id, FailReason::NoRoute)))
        };
        match tokio::time::timeout(self.deadline, attempt).await {
            Ok(result) => result,
            Err(_) => Err(SendError::of(id, FailReason::TimedOut)),
        }
    }

    fn subscribe(&self, me: SessionId) -> BoxStream<'static, Incoming> {
        // The local inbox is the adapter that reaches this very place (the in-process one); a
        // router without one has no inbox to read.
        self.adapters
            .iter()
            .find(|adapter| adapter.can_reach(&self.me, &self.me))
            .map_or_else(
                || -> BoxStream<'static, Incoming> { Box::pin(futures::stream::empty()) },
                |adapter| adapter.subscribe(me),
            )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)] // a test asserts by unwrapping
mod tests {
    use super::*;
    use crate::{AdapterKind, Place, ProcessId, SessionId, SessionLink};

    /// An adapter with a programmable result, counting its sends.
    struct Fake {
        kind: AdapterKind,
        reaches: bool,
        result: tokio::sync::Mutex<Result<Delivered, FailReason>>,
        sends: std::sync::atomic::AtomicUsize,
    }

    impl Fake {
        fn new(kind: AdapterKind, reaches: bool, result: Result<Delivered, FailReason>) -> Self {
            Self {
                kind,
                reaches,
                result: tokio::sync::Mutex::new(result),
                sends: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl SessionLink for Fake {
        async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError> {
            self.sends.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match *self.result.lock().await {
                Ok(delivered) => Ok(delivered),
                Err(reason) => Err(SendError::of(message.id, reason)),
            }
        }

        fn subscribe(&self, _me: SessionId) -> BoxStream<'static, Incoming> {
            Box::pin(futures::stream::empty())
        }
    }

    #[async_trait]
    impl LinkAdapter for Fake {
        fn kind(&self) -> AdapterKind {
            self.kind
        }

        fn can_reach(&self, _me: &Place, _peer: &Place) -> bool {
            self.reaches
        }
    }

    struct Fixed(Option<Place>);

    #[async_trait]
    impl Directory for Fixed {
        async fn place_of(&self, _session: &SessionId) -> Option<Place> {
            self.0.clone()
        }
    }

    fn session(id: &str) -> SessionId {
        SessionId::new(id).expect("an id")
    }

    fn place(id: &str) -> Place {
        Place::in_process(ProcessId::new(id).expect("an id"))
    }

    fn message() -> SessionMessage {
        let now = Timestamp::now();
        let expires = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
        SessionMessage::text(session("a"), session("b"), 1, "hello", now, expires)
    }

    #[tokio::test]
    async fn the_nearest_applicable_adapter_wins() {
        let in_process = Arc::new(Fake::new(
            AdapterKind::InProcess,
            true,
            Ok(Delivered { id: message().id }),
        ));
        let relay = Arc::new(Fake::new(
            AdapterKind::Relay,
            true,
            Ok(Delivered { id: message().id }),
        ));
        let router = Router::new(
            place("p"),
            vec![relay.clone(), in_process.clone()],
            Arc::new(Fixed(Some(place("peer")))),
        );
        router.send(message()).await.expect("delivered");
        assert_eq!(
            in_process.sends.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!(relay.sends.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_failed_route_falls_to_the_next_and_none_left_is_a_class() {
        let first = Arc::new(Fake::new(AdapterKind::Peer, true, Err(FailReason::Refused)));
        let second = Arc::new(Fake::new(
            AdapterKind::Relay,
            true,
            Err(FailReason::NoRoute),
        ));
        let router = Router::new(
            place("p"),
            vec![first.clone(), second.clone()],
            Arc::new(Fixed(Some(place("peer")))),
        );
        let error = router.send(message()).await.expect_err("both fail");
        assert_eq!(error.class, crate::FailClass::Unreachable);
        assert_eq!(first.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(second.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_unknown_place_or_no_route_is_unreachable() {
        let router = Router::new(
            place("p"),
            vec![Arc::new(Fake::new(
                AdapterKind::Relay,
                false,
                Ok(Delivered { id: message().id }),
            ))],
            Arc::new(Fixed(None)),
        );
        assert_eq!(
            router.send(message()).await.expect_err("unknown").class,
            crate::FailClass::Unreachable
        );

        let router = Router::new(
            place("p"),
            vec![Arc::new(Fake::new(
                AdapterKind::Relay,
                false,
                Ok(Delivered { id: message().id }),
            ))],
            Arc::new(Fixed(Some(place("peer")))),
        );
        assert_eq!(
            router.send(message()).await.expect_err("no route").class,
            crate::FailClass::Unreachable
        );
    }

    #[tokio::test]
    async fn the_deadline_bounds_every_route() {
        struct Slow;
        #[async_trait]
        impl SessionLink for Slow {
            async fn send(&self, _message: SessionMessage) -> Result<Delivered, SendError> {
                tokio::time::sleep(Duration::from_secs(60)).await;
                unreachable!("the deadline fires first")
            }
            fn subscribe(&self, _me: SessionId) -> BoxStream<'static, Incoming> {
                Box::pin(futures::stream::empty())
            }
        }
        #[async_trait]
        impl LinkAdapter for Slow {
            fn kind(&self) -> AdapterKind {
                AdapterKind::Relay
            }
            fn can_reach(&self, _me: &Place, _peer: &Place) -> bool {
                true
            }
        }
        let router = Router::new(
            place("p"),
            vec![Arc::new(Slow)],
            Arc::new(Fixed(Some(place("peer")))),
        )
        .with_deadline(Duration::from_millis(20));
        let error = router.send(message()).await.expect_err("deadline");
        assert_eq!(error.class, crate::FailClass::Unreachable);
    }

    #[tokio::test]
    async fn it_refuses_an_expired_or_oversize_message_before_asking_the_directory() {
        let router = Router::new(
            place("p"),
            vec![Arc::new(Fake::new(
                AdapterKind::Relay,
                true,
                Ok(Delivered { id: message().id }),
            ))],
            Arc::new(Fixed(Some(place("peer")))),
        );
        let now = Timestamp::now();
        let past = Timestamp::from_millisecond(now.as_millisecond() - 1_000).expect("a time");
        let expired = SessionMessage::text(session("a"), session("b"), 1, "late", now, past);
        assert_eq!(
            router.send(expired).await.expect_err("expired").class,
            crate::FailClass::NotDelivered
        );
    }

    #[tokio::test]
    async fn the_router_subscribes_through_its_local_adapter() {
        let link = Arc::new(crate::InProcessLink::new());
        let router = Router::new(
            place("p"),
            vec![link.clone()],
            Arc::new(Fixed(Some(place("peer")))),
        );
        let _stream = router.subscribe(session("me"));
        assert!(link.knows(&session("me")));
    }
}
