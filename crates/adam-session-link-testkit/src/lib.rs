//! The conformance suite every [`SessionLink`] adapter must pass, as `adam-store-testkit` does for
//! `Store` and `adam-notify-testkit` for `Notifier`.
//!
//! The rules are the plan's (another-context `plans/2026-12-01-session-messaging.agent.md` section
//! 5): a message is delivered once or `send` returns a coarse class; a repeat of the same
//! `(from, id)` is not delivered twice; an expired or oversize message is refused before delivery;
//! a refusal is not a delivery. [`BrokenLink`] breaks each rule on purpose once, and this crate's
//! own tests assert the suite catches each.
//!
//! ```ignore
//! async fn fixture() -> adam_session_link_testkit::Fixture {
//!     // an adapter and the pair of sessions it reaches
//! }
//! adam_session_link_testkit::session_link_conformance!(fixture);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // a test kit asserts by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_core::Timestamp;
use adam_session_link::{
    AckToken, AdapterKind, Delivered, Directory, FailClass, FailReason, InProcessLink, Incoming,
    LinkAdapter, MAX_BODY, Place, SendError, SessionId, SessionLink, SessionMessage,
};
use async_trait::async_trait;
use futures::StreamExt as _;
use futures::stream::BoxStream;

/// The link under test and the pair of sessions it must be able to carry a message between.
pub struct Fixture {
    /// The adapter.
    pub link: Arc<dyn SessionLink>,
    /// The sender.
    pub me: SessionId,
    /// A session the link reaches: the conformance subscribes to it.
    pub peer: SessionId,
}

impl Fixture {
    /// A fixture over an [`InProcessLink`], with a sender and a peer in one process.
    pub fn in_process() -> Self {
        let link = Arc::new(InProcessLink::new());
        Self {
            link,
            me: SessionId::new("conformance-a").expect("an id"),
            peer: SessionId::new("conformance-b").expect("an id"),
        }
    }
}

/// A message from `from` to `to`, expiring in a minute.
pub fn message(from: &SessionId, to: &SessionId) -> SessionMessage {
    let now = Timestamp::now();
    let expires = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
    SessionMessage::text(from.clone(), to.clone(), 1, "conformance", now, expires)
}

/// A message that expired a second ago.
pub fn expired(from: &SessionId, to: &SessionId) -> SessionMessage {
    let now = Timestamp::now();
    let past = Timestamp::from_millisecond(now.as_millisecond() - 1_000).expect("a time");
    SessionMessage::text(from.clone(), to.clone(), 1, "late", now, past)
}

/// A message whose body is one byte over [`MAX_BODY`].
pub fn oversize(from: &SessionId, to: &SessionId) -> SessionMessage {
    let now = Timestamp::now();
    let expires = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
    SessionMessage::text(
        from.clone(),
        to.clone(),
        1,
        vec![0u8; MAX_BODY + 1],
        now,
        expires,
    )
}

/// Run `send` and answer the first `count` deliveries with `answer`, returning what the peer saw.
async fn with_receiver(
    fixture: &Fixture,
    count: usize,
    answer: impl Fn(AckToken) + Send + Sync + 'static,
) -> (Result<Delivered, SendError>, Vec<SessionMessage>) {
    let mut stream = fixture.link.subscribe(fixture.peer.clone());
    let seen = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let seen_for_task = seen.clone();
    let task = tokio::spawn(async move {
        let mut handled = 0;
        while let Some(incoming) = stream.next().await {
            seen_for_task.lock().await.push(incoming.msg.clone());
            answer(incoming.ack);
            handled += 1;
            if handled >= count {
                // A duplicate would arrive next; give it a moment to be seen before ending.
                tokio::time::sleep(Duration::from_millis(20)).await;
                break;
            }
        }
    });
    let result = fixture.link.send(message(&fixture.me, &fixture.peer)).await;
    let _ = task.await;
    let seen = seen.lock().await.clone();
    (result, seen)
}

/// A message is delivered to the peer, and the send succeeds only when the peer acked it.
///
/// # Errors
///
/// What the link did wrong, as text.
pub async fn delivers_once(fixture: &Fixture) -> Result<(), String> {
    let (result, seen) = with_receiver(fixture, 1, AckToken::ack).await;
    if result.is_err() {
        return Err(format!("a delivered message answered {result:?}"));
    }
    if seen.len() != 1 {
        return Err(format!(
            "the peer saw {} deliveries, not one: {seen:?}",
            seen.len()
        ));
    }
    Ok(())
}

/// A repeat of the same `(from, id)` is not delivered twice.
///
/// # Errors
///
/// What the link did wrong, as text.
pub async fn a_repeat_is_not_delivered_twice(fixture: &Fixture) -> Result<(), String> {
    let mut stream = fixture.link.subscribe(fixture.peer.clone());
    let seen = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let seen_for_task = seen.clone();
    let task = tokio::spawn(async move {
        // Read what arrives, with a bound: the repeat this check is about may never come, and a
        // task that waits for it for ever would hang the suite rather than fail it.
        while let Ok(Some(incoming)) =
            tokio::time::timeout(Duration::from_millis(50), stream.next()).await
        {
            seen_for_task.lock().await.push(incoming.msg.clone());
            incoming.ack.ack();
        }
    });
    let mut first = message(&fixture.me, &fixture.peer);
    first.id = adam_session_link::MessageId::from_bytes([7; 16]);
    let result = fixture.link.send(first.clone()).await;
    if result.is_err() {
        return Err(format!("the first send answered {result:?}"));
    }
    let again = fixture.link.send(first).await;
    if again.is_err() {
        return Err(format!(
            "a repeat should be answered as delivered, not {again:?}"
        ));
    }
    tokio::time::sleep(Duration::from_millis(30)).await;
    let _ = task.await;
    let seen = seen.lock().await.clone();
    if seen.len() != 1 {
        return Err(format!(
            "the peer saw {} deliveries of one id, not one",
            seen.len()
        ));
    }
    Ok(())
}

/// A receiver that refuses the message makes `send` fail with a coarse class, not succeed.
///
/// # Errors
///
/// What the link did wrong, as text.
pub async fn a_refusal_is_not_a_delivery(fixture: &Fixture) -> Result<(), String> {
    let (result, _) = with_receiver(fixture, 1, |ack| ack.fail(FailReason::Refused)).await;
    match result {
        Err(error) if error.class == FailClass::NotDelivered => Ok(()),
        Err(error) => Err(format!("a refusal answered class {}", error.class)),
        Ok(delivered) => Err(format!("a refusal answered delivered: {delivered:?}")),
    }
}

/// An expired message is refused before delivery, with the `not_delivered` class.
///
/// # Errors
///
/// What the link did wrong, as text.
pub async fn an_expired_message_is_refused(fixture: &Fixture) -> Result<(), String> {
    let message = expired(&fixture.me, &fixture.peer);
    match fixture.link.send(message).await {
        Err(error) if error.class == FailClass::NotDelivered => Ok(()),
        Err(error) => Err(format!("an expired message answered class {}", error.class)),
        Ok(delivered) => Err(format!("an expired message was delivered: {delivered:?}")),
    }
}

/// A message over [`MAX_BODY`] is refused before delivery, with the `not_delivered` class.
///
/// # Errors
///
/// What the link did wrong, as text.
pub async fn an_oversize_message_is_refused(fixture: &Fixture) -> Result<(), String> {
    let message = oversize(&fixture.me, &fixture.peer);
    match fixture.link.send(message).await {
        Err(error) if error.class == FailClass::NotDelivered => Ok(()),
        Err(error) => Err(format!(
            "an oversize message answered class {}",
            error.class
        )),
        Ok(delivered) => Err(format!("an oversize message was delivered: {delivered:?}")),
    }
}

/// A message to a session the link cannot reach fails with the `unreachable` class.
///
/// # Errors
///
/// What the link did wrong, as text.
pub async fn an_unknown_session_is_unreachable(fixture: &Fixture) -> Result<(), String> {
    let nowhere = SessionId::new("conformance-nowhere").expect("an id");
    match fixture.link.send(message(&fixture.me, &nowhere)).await {
        Err(error) if error.class == FailClass::Unreachable => Ok(()),
        Err(error) => Err(format!("an unknown session answered class {}", error.class)),
        Ok(delivered) => Err(format!("an unknown session was delivered: {delivered:?}")),
    }
}

/// The conformance suite for one [`SessionLink`] adapter: the five rules above, as tests.
///
/// The argument is a path to an `async fn() -> Fixture`.
#[macro_export]
macro_rules! session_link_conformance {
    ($make:path) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_message_is_delivered_once_and_acked() {
            let fixture = $make().await;
            let result = $crate::delivers_once(&fixture).await;
            assert!(result.is_ok(), "{result:?}");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_repeat_of_one_id_is_not_delivered_twice() {
            let fixture = $make().await;
            let result = $crate::a_repeat_is_not_delivered_twice(&fixture).await;
            assert!(result.is_ok(), "{result:?}");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_refusal_is_a_class_and_not_a_delivery() {
            let fixture = $make().await;
            let result = $crate::a_refusal_is_not_a_delivery(&fixture).await;
            assert!(result.is_ok(), "{result:?}");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn an_expired_message_is_refused() {
            let fixture = $make().await;
            let result = $crate::an_expired_message_is_refused(&fixture).await;
            assert!(result.is_ok(), "{result:?}");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn an_oversize_message_is_refused() {
            let fixture = $make().await;
            let result = $crate::an_oversize_message_is_refused(&fixture).await;
            assert!(result.is_ok(), "{result:?}");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn an_unknown_session_is_unreachable() {
            let fixture = $make().await;
            let result = $crate::an_unknown_session_is_unreachable(&fixture).await;
            assert!(result.is_ok(), "{result:?}");
        }
    };
}

/// Which rule a [`BrokenLink`] breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Violation {
    /// Delivers the same message twice.
    DeliversTwice,
    /// Answers the ack as `Refused` even when the peer acked.
    NeverAcks,
    /// Delivers an expired message.
    AcceptsExpired,
    /// Delivers an oversize message.
    AcceptsOversize,
}

/// An adapter that breaks one rule on purpose, so the suite is shown to catch it.
pub struct BrokenLink {
    inner: InProcessLink,
    violation: Violation,
}

impl BrokenLink {
    /// A broken adapter that breaks `violation`.
    pub fn new(violation: Violation) -> Self {
        Self {
            inner: InProcessLink::with_ack_timeout(Duration::from_millis(50)),
            violation,
        }
    }

    /// A fixture over this broken adapter.
    pub fn fixture(violation: Violation) -> Fixture {
        Fixture {
            link: Arc::new(Self::new(violation)),
            me: SessionId::new("broken-a").expect("an id"),
            peer: SessionId::new("broken-b").expect("an id"),
        }
    }
}

#[async_trait]
impl SessionLink for BrokenLink {
    async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError> {
        match self.violation {
            Violation::AcceptsExpired | Violation::AcceptsOversize => {
                // Strip the property the rule checks, then deliver.
                let mut message = message;
                let now = Timestamp::now();
                message.expires_at =
                    Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
                if self.violation == Violation::AcceptsOversize {
                    message.body = bytes::Bytes::from_static(b"small");
                }
                self.inner.send(message).await
            }
            Violation::DeliversTwice => {
                // A fresh id for the second copy, so the inner adapter's id table does not drop it:
                // the peer sees the same message twice, which is what this violation means.
                let mut second = message.clone();
                second.id = adam_session_link::MessageId::from_bytes([9; 16]);
                let first = self.inner.send(message).await?;
                let _ = self.inner.send(second).await?;
                Ok(first)
            }
            Violation::NeverAcks => {
                let mut stream = self.inner.subscribe(message.to.clone());
                tokio::spawn(async move {
                    while let Some(incoming) = stream.next().await {
                        // Keep the token alive without answering: the sender times out.
                        std::mem::forget(incoming.ack);
                    }
                });
                self.inner.send(message).await
            }
        }
    }

    fn subscribe(&self, me: SessionId) -> BoxStream<'static, Incoming> {
        self.inner.subscribe(me)
    }
}

#[async_trait]
impl LinkAdapter for BrokenLink {
    fn kind(&self) -> AdapterKind {
        AdapterKind::InProcess
    }

    fn can_reach(&self, _me: &Place, _peer: &Place) -> bool {
        true
    }
}

#[async_trait]
impl Directory for BrokenLink {
    async fn place_of(&self, _session: &SessionId) -> Option<Place> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn in_process() -> Fixture {
        Fixture::in_process()
    }

    session_link_conformance!(in_process);

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_suite_catches_a_link_that_delivers_twice() {
        let fixture = BrokenLink::fixture(Violation::DeliversTwice);
        assert!(a_repeat_is_not_delivered_twice(&fixture).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_suite_catches_a_link_that_never_acks() {
        let fixture = BrokenLink::fixture(Violation::NeverAcks);
        assert!(delivers_once(&fixture).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_suite_catches_a_link_that_accepts_an_expired_message() {
        let fixture = BrokenLink::fixture(Violation::AcceptsExpired);
        assert!(
            crate::an_expired_message_is_refused(&fixture)
                .await
                .is_err()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_suite_catches_a_link_that_accepts_an_oversize_message() {
        let fixture = BrokenLink::fixture(Violation::AcceptsOversize);
        assert!(
            crate::an_oversize_message_is_refused(&fixture)
                .await
                .is_err()
        );
    }
}
