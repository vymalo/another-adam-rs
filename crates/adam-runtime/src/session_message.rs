//! Session messaging in the loop (session messaging, card C11, ANR-1725).
//!
//! One session of a person sends a message to another with [`adam_session_link`]. This module is
//! the receiving end: the two inbox kinds the loop reads, the [`Inbound`] each becomes, and
//! [`SessionInbox`], which delivers one session's messages into the run that already serves it and
//! answers the sender's ack after the commit.
//!
//! **A session message never starts a run.** It lands in the inbox of a run that exists — parked,
//! runnable or working, where the loop reads it as it reads a steer — and a message that would
//! need a new run is refused as `not_delivered`. Starting a run from a session message touches
//! ADR-0033's closed `src` set and the person envelope, and the card's scope comment defers it.
//!
//! **A repeat id is dropped.** The runtime does not deduplicate [`Inbound`] in general
//! ([`Runtime::deliver`](crate::Runtime::deliver)); this hook delivers through
//! [`Runtime::deliver_once`](crate::Runtime::deliver_once), so a replayed step or a second route
//! leaves one item.

use adam_core::RunId;
use adam_session_link::{
    Delivered, DeliveryFailed, DynSessionLink, FailReason, Incoming, SendError, SessionId,
    SessionMessage,
};
use futures::StreamExt as _;
use serde_json::json;

use crate::{Inbound, Runtime};

/// The inbox kind of a message one session sends another of the same person.
pub const SESSION_MESSAGE_KIND: &str = "session.message";

/// The inbox kind of the notice a sender's own inbox gets when a send failed after the call that
/// asked for it was gone ([`DeliveryFailed`]).
pub const SESSION_DELIVERY_FAILED_KIND: &str = "session.delivery_failed";

/// The inbox item `message` becomes for the run that serves the receiving session.
///
/// Its id is the message's own ([`MessageId::hex`](adam_session_link::MessageId::hex)), so a
/// repeat is dropped. Its words are under `text`, which the loop reads as a user message, with one
/// line naming the sending session in front: the model must know whose words these are, and the
/// person's own message and another session's are not the same thing.
pub fn session_message_inbound(message: &SessionMessage) -> Inbound {
    let text = String::from_utf8_lossy(&message.body);
    Inbound::new(
        SESSION_MESSAGE_KIND,
        json!({
            "text": format!(
                "A message from another session of the same person ({}):\n{text}",
                message.from
            ),
            "from": message.from.as_str(),
            "messageId": message.id.hex(),
            "seq": message.seq,
        }),
    )
    .with_id(message.id.hex())
}

/// The inbox item a delivery failure becomes, for the sender's own inbox.
///
/// Its id is the failed message's, so the same failure told twice leaves one item.
pub fn delivery_failed_inbound(notice: &DeliveryFailed) -> Inbound {
    Inbound::new(SESSION_DELIVERY_FAILED_KIND, notice.payload()).with_id(notice.id.hex())
}

/// The receiving end of session messaging: delivers the messages a [`SessionLink`] brings for a
/// session into the run that serves it, and tells a sender's own inbox when a send failed after
/// the call that asked for it was gone.
///
/// The host makes one over its runtime and its link, shares it with the `session_send` tool
/// (`adam_llm_agent::SessionSend`) and calls [`serve`](Self::serve) once for each session it hosts.
///
/// [`SessionLink`]: adam_session_link::SessionLink
#[derive(Clone)]
pub struct SessionInbox {
    runtime: Runtime,
    link: DynSessionLink,
}

impl std::fmt::Debug for SessionInbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionInbox").finish_non_exhaustive()
    }
}

impl SessionInbox {
    /// The hook over `runtime`, whose messages go out on `link`.
    pub fn new(runtime: Runtime, link: DynSessionLink) -> Self {
        Self { runtime, link }
    }

    /// The link the messages go out on.
    pub fn link(&self) -> &DynSessionLink {
        &self.link
    }

    /// The runtime the messages land in.
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// Deliver `message` into `run`: one inbox item of kind [`SESSION_MESSAGE_KIND`] whose id is
    /// the message's, dropped when the run already holds that id.
    ///
    /// A run that is gone (`NotFound`, or `Finished`) is `not_delivered`: a session message never
    /// starts a run, and the sender retries nothing. Any other store failure is `not_delivered`
    /// too and is logged; the precise reason never leaves the log.
    ///
    /// # Errors
    ///
    /// The coarse [`SendError`] the sender is told: the message's id and `not_delivered`.
    pub async fn deliver(
        &self,
        run: RunId,
        message: SessionMessage,
    ) -> Result<Delivered, SendError> {
        let id = message.id;
        match self
            .runtime
            .deliver_once(run, session_message_inbound(&message))
            .await
        {
            Ok(_) => Ok(Delivered { id }),
            Err(e) => {
                tracing::warn!(
                    %run,
                    message = %id,
                    error = %adam_error::report(&e),
                    "a session message was not delivered"
                );
                Err(SendError::of(id, FailReason::Refused))
            }
        }
    }

    /// Tell `run`, the sender's own inbox, that `notice`'s message was not delivered: one inbox
    /// item of kind [`SESSION_DELIVERY_FAILED_KIND`], dropped when the run already holds that id.
    ///
    /// Answers whether the item was appended. `false` when the run already had it, and when the
    /// run is gone too — the case the caller logs and nothing else.
    pub async fn notify_failed(&self, run: RunId, notice: &DeliveryFailed) -> bool {
        match self
            .runtime
            .deliver_once(run, delivery_failed_inbound(notice))
            .await
        {
            Ok(appended) => appended,
            Err(e) => {
                tracing::warn!(
                    %run,
                    message = %notice.id,
                    error = %adam_error::report(&e),
                    "the sender's inbox is gone too; the delivery failure is only in the log"
                );
                false
            }
        }
    }

    /// Serve `me`: every message the link brings for `me` goes into the run `target` answers, and
    /// the sender's ack follows the commit.
    ///
    /// `target` is the run that serves the session **now** — its latest round, as the host knows
    /// it. Answering `None` refuses the message as `not_delivered`: the session has no run, and a
    /// message never starts one. A run that finished between the answer and the commit is refused
    /// the same way.
    ///
    /// The task ends when the link's stream for `me` ends (its link is dropped).
    pub fn serve(
        &self,
        me: SessionId,
        target: impl Fn() -> Option<RunId> + Send + Sync + 'static,
    ) -> tokio::task::JoinHandle<()> {
        let mut stream = self.link.subscribe(me);
        let inbox = self.clone();
        tokio::spawn(async move {
            while let Some(Incoming { msg, ack }) = stream.next().await {
                let Some(run) = target() else {
                    ack.fail(FailReason::Refused);
                    continue;
                };
                match inbox.deliver(run, msg).await {
                    Ok(_) => ack.ack(),
                    Err(_) => ack.fail(FailReason::Refused),
                }
            }
        })
    }
}

/// The kinds are the ones the port's [`DeliveryFailed`] names, held equal by a test.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)] // a test asserts by unwrapping
mod tests {
    use super::*;
    use adam_session_link::{FailClass, MessageId};

    fn message() -> SessionMessage {
        let now = adam_core::Timestamp::now();
        let expires =
            adam_core::Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
        SessionMessage::text(
            SessionId::new("a").expect("an id"),
            SessionId::new("b").expect("an id"),
            7,
            "hello",
            now,
            expires,
        )
    }

    #[test]
    fn the_kinds_are_the_ports_own() {
        assert_eq!(SESSION_MESSAGE_KIND, "session.message");
        assert_eq!(SESSION_DELIVERY_FAILED_KIND, DeliveryFailed::KIND);
    }

    #[test]
    fn a_message_names_its_sender_and_carries_its_id() {
        let message = message();
        let inbound = session_message_inbound(&message);
        assert_eq!(inbound.kind, SESSION_MESSAGE_KIND);
        assert_eq!(inbound.id, message.id.hex());
        assert_eq!(inbound.payload["from"], "a");
        assert_eq!(inbound.payload["seq"], 7);
        let text = inbound.payload["text"].as_str().expect("a text");
        assert!(
            text.contains("another session of the same person (a)"),
            "{text}"
        );
        assert!(text.ends_with("hello"), "{text}");
    }

    #[test]
    fn a_failure_notice_carries_the_payload_and_the_id() {
        let id = MessageId::from_bytes([2; 16]);
        let notice = DeliveryFailed {
            id,
            class: FailClass::NotDelivered,
            to: SessionId::new("b").expect("an id"),
        };
        let inbound = delivery_failed_inbound(&notice);
        assert_eq!(inbound.kind, SESSION_DELIVERY_FAILED_KIND);
        assert_eq!(inbound.id, id.hex());
        assert_eq!(inbound.payload, notice.payload());
    }
}
