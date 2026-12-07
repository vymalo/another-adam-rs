# adam-session-link

The port a session sends a message to another session of the **same person** with (session
messaging, card C1). It is the seam the rest of the framework does not have: `child-sessions/v1` is
parent to its own children, `ask_agent` needs the orchestrator, and steer is person to run. A
message here goes from one session to another, across locations, and lands in the receiver's
committed inbox.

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

A **session is a chain of rounds**, and a notification is never the truth (rule 5): the receiver's
committed inbox is. The sender keeps **no outbox** past the call; a second route may deliver twice,
and the receiver's adapter drops a repeat by `(from, id)` until the message's `expires_at` plus a
margin ([`SeenIds`]). The edge's replay store is separate and stops a replayed signature.

## What is here

| Item | What |
|---|---|
| `SessionId`, `ProcessId`, `DeviceId`, `NetworkHint` | the ids, validated (non-empty, at most 128 bytes, no control character). The person is never in a `SessionId`: it comes from the certificate |
| `Place` | where a session runs: process, device and network hint, as the host knows them |
| `SessionMessage` | id, from, to, seq, in_reply_to, sent_at, expires_at, kind, body (at most 64 KiB; bigger is an artifact reference) |
| `Kind`, `AdapterKind`, `FailClass`, `FailReason` | closed on purpose (rule 3): a new variant fails to compile in every host |
| `SessionLink`, `LinkAdapter` | the port, and the route an adapter adds (`kind`, `can_reach`); `DynSessionLink` is the port behind one `Arc` |
| `InProcessLink` | both sessions in one process: a registry of subscribers, an ack per delivery, the id table. The first route the router tries |
| `Router` | one `SessionLink` over the host's adapters: **nearby first** (in-process, peer, relay), each applicable adapter in turn, the whole attempt bounded by `send_deadline` (30 s, the proposal's floor) |
| `DeliveryFailed` | the `session.delivery_failed` notice a sender's inbox gets when its caller is gone (row 427); C11 (ANR-1725) wires it into the loop |
| `MessageSigner`, `MessageVerifier`, `Directory` | the host's traits: the key, the same-person check, and the place registry |

## Rules this crate keeps

- **A closed enum stays closed**: `AdapterKind`, `Kind`, `FailClass`, `FailReason`.
- **An error carries a class** (`adam_error::Classify`): a failed send is `Transient`.
- **No driver type in a trait signature** (rule 2), and no key, no signed byte, no private format.
- The registry's lock is a `std` one, held for a map lookup only, never across an `await`.

## The testkit

[`adam-session-link-testkit`](../adam-session-link-testkit/README.md) holds
`session_link_conformance!`, the suite every adapter must pass, and a `BrokenLink` that breaks each
rule on purpose once so the suite is shown to catch it.
