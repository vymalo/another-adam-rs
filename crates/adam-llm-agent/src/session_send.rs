//! The `session_send` tool (session messaging, card C11, ANR-1725): one session of a person sends
//! a message to another of the person's sessions.
//!
//! The tool is the sender's end of [`adam_session_link`]. It answers the model with one of the
//! port's coarse words and the message id — `delivered`, `not_delivered` or `unreachable` — and
//! never with the precise reason, which stays in the log (row 479 of the plan). A session message
//! lands in the inbox of a run that already exists and never starts one: the receiving side is
//! [`adam_runtime::SessionInbox`], whose `serve` refuses a session that has no run.
//!
//! Two things make a send repeatable, because a journaled step may run again after a crash:
//!
//! * the message id is derived from the run and the call ([`message_id`]), so a replay sends the
//!   same id and the link's id table ([`adam_session_link::SeenIds`]) answers it as delivered
//!   without a second delivery;
//! * the sequence number is the clock, floored by the last one this process gave, so a replay that
//!   comes after another send does not go backwards.
//!
//! A send that fails after the call that asked for it is gone — the run was cancelled, or the
//! step was dropped — lands in the sender's own inbox as a `session.delivery_failed` notice
//! ([`adam_runtime::SESSION_DELIVERY_FAILED_KIND`]). If the sender's inbox is gone too, it is the
//! log only.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::Duration;

use adam_core::Timestamp;
use adam_model::ToolSpec;
use adam_runtime::SessionInbox;
use adam_session_link::{
    DeliveryFailed, DynSessionLink, FailClass, Kind, MAX_BODY, MessageId, SessionId, SessionMessage,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::tool::{StepStyle, Tool, ToolCtx, ToolError, ToolOutput};

/// The name of the tool that sends a message to another session of the person.
pub const SESSION_SEND: &str = "session_send";

/// The most characters of a message's words: the port's own body bound, in bytes.
pub const MAX_SESSION_MESSAGE_BYTES: usize = MAX_BODY;

/// How long a message may sit before the receiver refuses it: ten minutes, the plan's ceiling.
pub const SESSION_MESSAGE_TTL: Duration = Duration::from_secs(600);

/// The longest one send may run: the link's own deadline (30 s) and room for the commit.
pub const SESSION_SEND_TIME_LIMIT: Duration = Duration::from_secs(60);

/// The `session_send` tool: the sender's end of a [`SessionInbox`].
pub struct SessionSend {
    inbox: Arc<SessionInbox>,
    /// The last sequence number this process gave: the clock floors it, so a send that comes after
    /// another never goes backwards within the process. A restart starts from the clock again,
    /// which is later than every number the process gave before it unless the clock went back.
    seq: AtomicU64,
}

impl SessionSend {
    /// The tool over `inbox`, whose link carries the messages.
    pub fn new(inbox: Arc<SessionInbox>) -> Self {
        Self {
            inbox,
            seq: AtomicU64::new(0),
        }
    }

    /// The link the tool sends on.
    pub fn link(&self) -> &DynSessionLink {
        self.inbox.link()
    }

    /// The next sequence number: the clock in milliseconds, at least one past the last.
    fn next_seq(&self) -> u64 {
        let now = u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0);
        loop {
            let last = self.seq.load(SeqCst);
            let next = now.max(last.saturating_add(1));
            if self
                .seq
                .compare_exchange(last, next, SeqCst, SeqCst)
                .is_ok()
            {
                return next;
            }
        }
    }
}

/// The session a run sends as: the session it is a round of, or its conversation for a run that is
/// nobody's round. `None` for a run with neither, which cannot send.
pub(crate) fn sender_of(ctx: &ToolCtx) -> Option<SessionId> {
    let text = match ctx.session() {
        Some(header) => header.id.to_string(),
        None => ctx.conversation_id()?.to_owned(),
    };
    SessionId::new(text).ok()
}

/// The id a send from `ctx` carries: a function of the run and the call, so a replay of the
/// journaled step sends the same id and the receiver drops the repeat.
fn message_id(ctx: &ToolCtx) -> MessageId {
    let mut hasher = Sha256::new();
    hasher.update(ctx.run_id().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(ctx.call_id().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    MessageId::from_bytes(bytes)
}

/// The switch the person set on the sending session: `false` only when the session says so.
fn may_send(ctx: &ToolCtx) -> bool {
    ctx.session()
        .and_then(|header| header.config.as_ref())
        .and_then(|config| config.session_send)
        != Some(false)
}

fn refuse(why: impl Into<String>) -> Result<ToolOutput, ToolError> {
    Ok(ToolOutput::error(why))
}

#[async_trait]
impl Tool for SessionSend {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SESSION_SEND.to_owned(),
            description: "Send a message to another session of the same person. The other \
                          session reads it as a person's message, in a run it already has: a \
                          session with no run is not started, and the send is `not_delivered`. \
                          The result is `delivered`, `not_delivered` or `unreachable` with the \
                          message id."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "to": {
                        "type": "string",
                        "maxLength": 128,
                        "description": "The id of the session to send to.",
                    },
                    "message": {
                        "type": "string",
                        "maxLength": MAX_SESSION_MESSAGE_BYTES,
                        "description": "What to tell that session.",
                    },
                },
                "required": ["to", "message"],
                "additionalProperties": false,
            }),
        }
    }

    fn time_limit(&self) -> Option<Duration> {
        Some(SESSION_SEND_TIME_LIMIT)
    }

    fn step_style(&self) -> StepStyle {
        StepStyle::default().with_label("Message session")
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let Some(to) = args.get("to").and_then(Value::as_str).map(str::trim) else {
            return refuse(format!(
                "`{SESSION_SEND}` needs `to`, the id of the session to send to"
            ));
        };
        let to = match SessionId::new(to) {
            Ok(to) => to,
            Err(why) => {
                return refuse(format!(
                    "`{SESSION_SEND}` needs `to`, the id of the session to send to: {why}"
                ));
            }
        };
        let Some(message) = args.get("message").and_then(Value::as_str) else {
            return refuse(format!(
                "`{SESSION_SEND}` needs `message`, a non-empty string"
            ));
        };
        if message.trim().is_empty() {
            return refuse("`message` is empty: say what to tell the session");
        }
        if message.len() > MAX_SESSION_MESSAGE_BYTES {
            return refuse(format!(
                "`message` is {} bytes; at most {MAX_SESSION_MESSAGE_BYTES}",
                message.len()
            ));
        }
        if !may_send(ctx) {
            return refuse(
                "not_delivered: this session may not send messages; the person turned \
                 `session_send` off for it",
            );
        }
        let Some(from) = sender_of(ctx) else {
            return refuse("not_delivered: this run has no session of its own to send from");
        };
        let id = message_id(ctx);
        let now = Timestamp::now();
        let ttl = i64::try_from(SESSION_MESSAGE_TTL.as_millis()).unwrap_or(i64::MAX);
        let expires_at =
            Timestamp::from_millisecond(now.as_millisecond().saturating_add(ttl)).unwrap_or(now);
        let message = SessionMessage {
            id,
            from,
            to: to.clone(),
            seq: self.next_seq(),
            in_reply_to: None,
            sent_at: now,
            expires_at,
            kind: Kind::Text,
            body: message.as_bytes().to_vec().into(),
        };
        // The send runs on a task of its own so that a call that is dropped — the run cancelled, or
        // the step stopped — still learns how it ended: the failure is delivered to the sender's
        // own inbox as a `session.delivery_failed` notice, which the run reads if it is still there
        // and the log keeps otherwise (row 427 of the plan).
        let (tx, rx) = tokio::sync::oneshot::channel();
        let link = Arc::clone(self.inbox.link());
        let inbox = Arc::clone(&self.inbox);
        let sender_run = ctx.run_id();
        tokio::spawn(async move {
            let outcome = link.send(message).await;
            let answerable = tx.send(outcome.clone()).is_ok();
            if answerable {
                return;
            }
            if let Err(failed) = outcome {
                let notice = DeliveryFailed {
                    id: failed.id,
                    class: failed.class,
                    to,
                };
                if !inbox.notify_failed(sender_run, &notice).await {
                    tracing::warn!(
                        message = %notice.id,
                        class = %notice.class,
                        "a send failed after its call was gone, and the sender's inbox is gone too"
                    );
                }
            }
        });
        match rx.await {
            Ok(Ok(delivered)) => Ok(ToolOutput::text(format!("delivered {}", delivered.id))),
            Ok(Err(failed)) => {
                // The precise reason is the link's to log (row 479); the model is told the class.
                tracing::warn!(
                    message = %failed.id,
                    class = %failed.class,
                    "a session message was not delivered"
                );
                let word = match failed.class {
                    FailClass::NotDelivered => "not_delivered",
                    FailClass::Unreachable => "unreachable",
                };
                Ok(ToolOutput::error(format!("{word} {}", failed.id)))
            }
            // The task that carried the send is gone (it panicked): the call has no answer.
            Err(_) => Err(ToolError::Permanent(
                "the send ended without an answer".to_owned(),
            )),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)] // a test asserts by unwrapping
mod tests {
    use super::*;

    #[test]
    fn the_body_bound_is_the_ports() {
        assert_eq!(MAX_SESSION_MESSAGE_BYTES, adam_session_link::MAX_BODY);
        assert!(SESSION_SEND_TIME_LIMIT > adam_session_link::DEFAULT_SEND_DEADLINE);
    }
}
