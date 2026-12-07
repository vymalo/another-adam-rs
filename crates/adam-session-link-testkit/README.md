# adam-session-link-testkit

The conformance suite every [`SessionLink`](../adam-session-link/README.md) adapter must pass, as
`adam-store-testkit` does for `Store` and `adam-notify-testkit` for `Notifier`.

```rust
async fn fixture() -> adam_session_link_testkit::Fixture {
    adam_session_link_testkit::Fixture::in_process()
}
adam_session_link_testkit::session_link_conformance!(fixture);
```

The suite is the plan's delivery rules (another-context
`plans/2026-12-01-session-messaging.agent.md` section 5):

| Rule | Check |
|---|---|
| a message is delivered once, and `send` succeeds only after the peer acked | `delivers_once` |
| a repeat of the same `(from, id)` is not delivered twice | `a_repeat_is_not_delivered_twice` |
| a receiver that refuses makes `send` fail with `not_delivered`, not succeed | `a_refusal_is_not_a_delivery` |
| an expired message is refused before delivery | `an_expired_message_is_refused` |
| a message over 64 KiB is refused before delivery | `an_oversize_message_is_refused` |
| a session the link cannot reach fails with `unreachable` | `an_unknown_session_is_unreachable` |

[`BrokenLink`] breaks one rule on purpose, one [`Violation`] at a time, and this crate's own tests
assert the suite catches each: a `delivers_twice` adapter fails the repeat check, a `never_acks` one
fails the delivery check, an `accepts_expired` one fails the expiry check and an `accepts_oversize`
one the size check.
