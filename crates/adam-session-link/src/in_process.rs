//! The in-process adapter: both sessions run in this process, so no wire, no key and no signature
//! is involved.
//!
//! It is the first adapter the router tries (nearby first, owner 2026-12-01), and the one the
//! embedded engine and a worker's own sessions use. A send is answered only when the receiver's
//! host called [`AckToken::ack`](crate::AckToken::ack) on the [`Incoming`](crate::Incoming) it
//! received; a token dropped without an answer fails the send as `Refused`, and a host that does
//! not answer within the deadline fails it as `TimedOut`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_core::Timestamp;
use async_trait::async_trait;
use futures::stream::BoxStream;
use tokio::sync::mpsc;

use crate::dedupe::SeenIds;
use crate::{
    AckToken, AdapterKind, Delivered, FailReason, Incoming, LinkAdapter, Place, SendError,
    SessionId, SessionLink, SessionMessage,
};

/// The queue depth of one session's deliveries: a host that does not read stops its senders after
/// this many.
pub const INBOX_DEPTH: usize = 64;

/// The margin after a message's expiry an id is still remembered: five minutes.
pub const SEEN_MARGIN: Duration = Duration::from_secs(300);

/// The in-process adapter: a registry of the sessions of this process.
///
/// Cloning is cheap and shares the registry: every clone reaches the same sessions. The registry's
/// lock is a `std` one, held only for a map lookup and an insert, never across an `await`.
#[derive(Clone)]
pub struct InProcessLink {
    inner: Arc<Cell<Inner>>,
    ack_timeout: Duration,
}

struct Inner {
    subscribers: HashMap<SessionId, mpsc::Sender<Incoming>>,
    seen: SeenIds,
}

impl Default for InProcessLink {
    fn default() -> Self {
        Self::new()
    }
}

impl InProcessLink {
    /// An adapter whose sends wait at most [`crate::DEFAULT_SEND_DEADLINE`] for an ack.
    pub fn new() -> Self {
        Self::with_ack_timeout(crate::DEFAULT_SEND_DEADLINE)
    }

    /// An adapter whose sends wait at most `ack_timeout` for an ack.
    pub fn with_ack_timeout(ack_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Cell::new(Inner {
                subscribers: HashMap::new(),
                seen: SeenIds::new(SEEN_MARGIN),
            })),
            ack_timeout,
        }
    }

    /// How many sessions are subscribed right now, for a test and an operator.
    pub fn subscribers(&self) -> usize {
        self.inner.read(|inner| inner.subscribers.len())
    }

    /// Whether `session` has a subscriber: a send to it can be delivered.
    pub fn knows(&self, session: &SessionId) -> bool {
        self.inner
            .read(|inner| inner.subscribers.contains_key(session))
    }
}

/// What the registry answered a send with, decided inside one `Cell::with`.
enum Lookup {
    /// A repeat of an id already committed.
    Duplicate,
    /// No subscriber for the receiver.
    NoRoute,
    /// The receiver's queue.
    Sender(mpsc::Sender<Incoming>),
}

#[async_trait]
impl SessionLink for InProcessLink {
    async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError> {
        let id = message.id;
        let now = Timestamp::now();
        if !message.fits() {
            return Err(SendError::of(id, FailReason::TooLarge));
        }
        if now > message.expires_at {
            return Err(SendError::of(id, FailReason::Expired));
        }
        let (token, ack) = AckToken::channel();
        let from = message.from.clone();
        let expires_at = message.expires_at;
        let lookup = self.inner.with(|inner| {
            // A repeat (a second route reached the same adapter) is already committed: the sender
            // is answered as delivered and the subscriber sees the message once. A message that
            // was only *attempted* is not in the table: the entry is written after the ack below.
            if inner.seen.contains(&from, id, now) {
                return Lookup::Duplicate;
            }
            match inner.subscribers.get(&message.to).cloned() {
                Some(sender) => Lookup::Sender(sender),
                None => Lookup::NoRoute,
            }
        });
        let sender = match lookup {
            Lookup::Duplicate => return Ok(Delivered { id }),
            Lookup::NoRoute => return Err(SendError::of(id, FailReason::NoRoute)),
            Lookup::Sender(sender) => sender,
        };
        if sender
            .send(Incoming {
                msg: message,
                ack: token,
            })
            .await
            .is_err()
        {
            return Err(SendError::of(id, FailReason::Refused));
        }
        match tokio::time::timeout(self.ack_timeout, ack).await {
            Ok(Ok(Ok(()))) => {
                // The receiver committed it: only now is the id a repeat.
                self.inner
                    .with(|inner| inner.seen.remember(&from, id, expires_at, now));
                Ok(Delivered { id })
            }
            Ok(Ok(Err(reason))) => Err(SendError::of(id, reason)),
            Ok(Err(_)) => Err(SendError::of(id, FailReason::Refused)),
            Err(_) => Err(SendError::of(id, FailReason::TimedOut)),
        }
    }

    fn subscribe(&self, me: SessionId) -> BoxStream<'static, Incoming> {
        let (sender, receiver) = mpsc::channel(INBOX_DEPTH);
        // Registering replaces a previous subscription of the same session: one host reads a
        // session's inbox, and a second one is the host's replacement, not a second reader.
        self.inner
            .with(|inner| inner.subscribers.insert(me, sender));
        Box::pin(futures::stream::unfold(
            receiver,
            |mut receiver| async move { receiver.recv().await.map(|item| (item, receiver)) },
        ))
    }
}

#[async_trait]
impl LinkAdapter for InProcessLink {
    fn kind(&self) -> AdapterKind {
        AdapterKind::InProcess
    }

    fn can_reach(&self, me: &Place, peer: &Place) -> bool {
        me.process == peer.process
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)] // a test asserts by unwrapping
mod tests {
    use super::*;
    use crate::SessionMessage;
    use futures::StreamExt as _;

    fn session(id: &str) -> SessionId {
        SessionId::new(id).expect("an id")
    }

    fn place(id: &str) -> Place {
        Place::in_process(crate::ProcessId::new(id).expect("an id"))
    }

    fn message(from: &SessionId, to: &SessionId) -> SessionMessage {
        let now = Timestamp::now();
        let expires = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
        SessionMessage::text(from.clone(), to.clone(), 1, "hello", now, expires)
    }

    /// Subscribe `me`, answer each delivery with `answer`, and return the received messages.
    fn receiver(
        link: &InProcessLink,
        me: SessionId,
        answer: impl Fn(AckToken) + Send + 'static,
    ) -> tokio::task::JoinHandle<Vec<SessionMessage>> {
        let mut stream = link.subscribe(me);
        tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Some(incoming) = stream.next().await {
                seen.push(incoming.msg.clone());
                answer(incoming.ack);
            }
            seen
        })
    }

    #[tokio::test]
    async fn a_send_waits_for_the_ack_and_delivers_once() {
        let link = InProcessLink::new();
        let (a, b) = (session("a"), session("b"));
        let received = receiver(&link, b.clone(), AckToken::ack);
        let msg = message(&a, &b);
        let id = msg.id;
        let sent = link.send(msg).await.expect("delivered");
        assert_eq!(sent.id, id);
        // A repeat of the same id is answered delivered and not delivered again.
        let again = SessionMessage {
            id,
            ..message(&a, &b)
        };
        assert!(link.send(again).await.is_ok());
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(link);
        let seen = received.await.expect("the receiver task");
        assert_eq!(seen.len(), 1, "{seen:?}");
    }

    #[tokio::test]
    async fn no_subscriber_is_unreachable_and_a_refusal_is_not_delivered() {
        let link = InProcessLink::new();
        let (a, b) = (session("a"), session("b"));
        let error = link.send(message(&a, &b)).await.expect_err("no route");
        assert_eq!(error.class, crate::FailClass::Unreachable);

        let received = receiver(&link, b.clone(), |ack| ack.fail(FailReason::Refused));
        let error = link.send(message(&a, &b)).await.expect_err("refused");
        assert_eq!(error.class, crate::FailClass::NotDelivered);
        drop(link);
        let seen = received.await.expect("the receiver task");
        assert_eq!(seen.len(), 1, "the message reached the receiver once");
    }

    /// A send that failed is not a commit: the retry of the same id must be delivered, not answered
    /// `delivered` from a table that recorded the failed attempt (the regression this fixes).
    #[tokio::test]
    async fn a_failed_send_is_not_remembered_and_a_retry_delivers() {
        let link = InProcessLink::new();
        let (a, b) = (session("a"), session("b"));
        let msg = message(&a, &b);
        let id = msg.id;
        // No subscriber yet: the send fails, and the id must not be recorded as delivered.
        assert_eq!(
            link.send(msg.clone()).await.expect_err("no route").class,
            crate::FailClass::Unreachable
        );
        // A subscriber appears; the retry of the same id is delivered, not a false duplicate.
        let received = receiver(&link, b.clone(), AckToken::ack);
        let sent = link.send(msg).await.expect("delivered on the retry");
        assert_eq!(sent.id, id);
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(link);
        let seen = received.await.expect("the receiver task");
        assert_eq!(
            seen.len(),
            1,
            "the retry delivered the message once: {seen:?}"
        );
    }

    #[tokio::test]
    async fn a_host_that_does_not_answer_times_out() {
        let link = InProcessLink::with_ack_timeout(Duration::from_millis(30));
        let (a, b) = (session("a"), session("b"));
        // The receiver keeps the token alive without answering it, so the send waits and times
        // out rather than being refused by the token's own `Drop`.
        let received = receiver(&link, b.clone(), std::mem::forget);
        let error = link.send(message(&a, &b)).await.expect_err("no ack");
        assert_eq!(error.class, crate::FailClass::Unreachable);
        drop(link);
        let _ = received.await;
    }

    #[tokio::test]
    async fn an_expired_or_oversize_message_is_refused_before_delivery() {
        let link = InProcessLink::new();
        let (a, b) = (session("a"), session("b"));
        let now = Timestamp::now();
        let past = Timestamp::from_millisecond(now.as_millisecond() - 1_000).expect("a time");
        let expired = SessionMessage::text(a.clone(), b.clone(), 1, "late", now, past);
        assert_eq!(
            link.send(expired).await.expect_err("expired").class,
            crate::FailClass::NotDelivered
        );
        let big = SessionMessage::text(
            a.clone(),
            b.clone(),
            2,
            vec![0u8; crate::MAX_BODY + 1],
            now,
            Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time"),
        );
        assert_eq!(
            link.send(big).await.expect_err("too large").class,
            crate::FailClass::NotDelivered
        );
    }

    #[test]
    fn it_reaches_only_its_own_process() {
        let link = InProcessLink::new();
        let me = place("p1");
        assert!(link.can_reach(&me, &place("p1")));
        assert!(!link.can_reach(&me, &place("p2")));
        assert_eq!(link.kind(), AdapterKind::InProcess);
    }
}
