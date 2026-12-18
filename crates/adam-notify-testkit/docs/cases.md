# Notify testkit: cases

| Case | Pins down |
|---|---|
| `signal_reaches_the_other_side` | a signal crosses |
| `signal_reaches_the_publisher_too` | the publisher's own subscribers get it back |
| `signals_keep_order_from_one_publisher` | 50 signals, in order |
| `every_subscriber_gets_every_signal` | three subscribers on both sides each get all, in order |
| `events_cross_once_without_echo` | an event reaches the emitting side's and the other side's local sink once each |
| `oversize_event_does_not_break_the_stream` | a 20,000-character `Progress`, `Status` and signal: the `Status` arrives with a prefix of its detail, the `Progress` whole or not at all, and what follows arrives |
| `publish_never_blocks_without_listeners` | 5,000 publishes and 5,000 emits return within 5 s |

## The in-process variant

`tests/local.rs` runs the suite against `LocalNotifier` with `cases::local_pair()`. Both sides share one notifier and
one `BroadcastSink`, since one process has no transport. `events_cross_once_without_echo` is then only a harness
check. It matters for adapters that carry events, where an echo shows as a duplicate. The other six are meaningful as
they are. The Postgres adapter runs the suite from its own `tests/conformance.rs`.
