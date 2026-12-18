# adam-session-link

The port a session uses to message another session of the **same person** (session messaging, card C1). Nothing else
in the framework does this: `child-sessions/v1` is parent to child, `ask_agent` needs the orchestrator, steer is
person to run. A message here crosses locations and lands in the receiver's committed inbox.

The plan is in another-context (`plans/2026-12-01-session-messaging.agent.md`, rows 463 and 473 to 485). This crate
holds **no key and no signed wire format**: the host injects a `MessageSigner`, a `MessageVerifier` (ADR 0047) and a
`Directory`.

```rust
#[async_trait]
pub trait SessionLink: Send + Sync + 'static {
    async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError>;
    fn subscribe(&self, me: SessionId) -> BoxStream<'static, Incoming>;
}
```

`send` answers when the receiver's **signed ack** arrives (in process: `AckToken::ack`), or with a `SendError`: the
message id and a coarse `FailClass` (`not_delivered`, `unreachable`). The precise `FailReason` is log-only (row 479).
A token dropped unanswered fails as `refused`. No answer by the deadline is `timed_out`.

The receiver's committed inbox is the truth (rule 5). The sender keeps **no outbox**. A second route may deliver
twice, so the receiver's adapter drops a repeat by `(from, id)` until `expires_at` plus a margin (`SeenIds`). The
edge's replay store stops a replayed signature.

Testkit: [`adam-session-link-testkit`](../adam-session-link-testkit/README.md). [What is here](docs/items.md) · [Rules](docs/rules.md).
