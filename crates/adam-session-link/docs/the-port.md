# The port

The plan and the decisions are in another-context
(`plans/2026-12-01-session-messaging.agent.md`, `decisions-2026-12-01.md` rows 463 and 473 to 485).
This crate is public and holds **no key and no signed wire format**: the host injects a
[`MessageSigner`] and a [`MessageVerifier`] (as it injects the model's credentials, ADR 0047), and a
[`Directory`] for where sessions run.

## The port

```rust
#[async_trait]
pub trait SessionLink: Send + Sync + 'static {
    async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError>;
    fn subscribe(&self, me: SessionId) -> BoxStream<'static, Incoming>;
}
```

`send` answers when the receiver's **signed ack** arrives (or, in process, when its host called
`AckToken::ack`) or with a [`SendError`]: the message id and a coarse [`FailClass`]
(`not_delivered` or `unreachable`). The precise [`FailReason`] is a log-only value and never reaches
the wire (row 479). A token dropped without an answer fails the send as `refused`; a host that does
not answer within the deadline fails it as `timed_out`.
