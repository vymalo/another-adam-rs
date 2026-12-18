# adam-notify-testkit

The conformance suite for `adam_runtime::Notifier` implementations and the cross-process `EventSink` that ships with
them.

The **testkit** of the `Notifier` port in [`adam-runtime`](../adam-runtime/README.md). An adapter lists it as a
dev-dependency, so "passes the testkit" means "behaves like `LocalNotifier`, across processes". It is its own crate to
avoid a dev-dependency cycle, as [`adam-store-testkit`](../adam-store-testkit/README.md) is for `adam-core`. Adapter:
[`adam-notify-postgres`](../adam-notify-postgres/README.md). No Cargo features. `ADAM_TEST_REQUIRE_DB=1` fails a skipped suite.

```rust
async fn make_pair() -> Option<adam_notify_testkit::Pair> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    /* two Sides, each with its own pool, PgNotify::run spawned, wait_listening awaited */
}
adam_notify_testkit::notifier_conformance!(make_pair);
```

The caller needs `tokio` (`macros`, `rt-multi-thread`). Give each pair its own channel or topic so parallel cases do
not hear each other. 

- `notifier_conformance!(make)`: one `#[tokio::test]` per case (7). `make` is `async fn() -> Option<Pair>`; `None`
  skips the suite.
- `Side { notifier, sink, local }`: one process. `notifier` publishes its signals and receives everyone's. `sink` is
  what its runtime emits events into. `local` is the `BroadcastSink` events arrive at.
- `Pair`: two sides that reach each other, **both already listening**. `cases::*` are the cases; `cases::local_pair()`
  is the in-process pair.

[Cases](docs/cases.md) · [`LossyNotifier`](docs/lossy.md)
