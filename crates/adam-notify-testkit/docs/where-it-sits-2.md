# Where it sits (2)

| Case | What it pins down |
|---|---|
| `signal_reaches_the_other_side` | a signal crosses |
| `signal_reaches_the_publisher_too` | the publisher's own subscribers get it back |
| `signals_keep_order_from_one_publisher` | 50 signals, in order |
| `every_subscriber_gets_every_signal` | three subscribers on both sides, each gets all, in order |
| `events_cross_once_without_echo` | an event reaches the emitting side's and the other side's local sink once each, and nothing arrives twice |
| `oversize_event_does_not_break_the_stream` | a 20 000-character `Progress`, `Status` and signal: the `Status` still arrives with a prefix of its detail, a big `Progress` arrives whole or not at all, and what follows arrives |
| `publish_never_blocks_without_listeners` | 5 000 publishes and 5 000 emits return within 5 s |

```rust
async fn make_pair() -> Option<adam_notify_testkit::Pair> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    /* two Sides, each with its own pool, PgNotify::run spawned, wait_listening awaited */
}
adam_notify_testkit::notifier_conformance!(make_pair);
```
