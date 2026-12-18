# Where it sits

The **testkit** of the `Notifier` port in [`adam-runtime`](../../adam-runtime/README.md).
An adapter crate lists it as a dev-dependency and runs the same cases, so
"passes the testkit" means "behaves like `LocalNotifier`, across processes". It
is a separate crate from `adam-runtime` to avoid a dev-dependency cycle, the
same way [`adam-store-testkit`](../../adam-store-testkit/README.md) is separate
from `adam-core`.

## API at a glance

* `notifier_conformance!(make)` generates one `#[tokio::test]` per case (7). `make`
  is a path to `async fn() -> Option<Pair>`; `None` skips the suite (and fails
  under `ADAM_TEST_REQUIRE_DB=1`, see `adam_core::testing`).
* `Side { notifier, sink, local }`, `Side::new(..)`: one process. `notifier`
  publishes this process's signals and receives everyone's; `sink` is what this
  process's runtime emits events into; `local` is the `BroadcastSink` events
  arrive at.
* `Pair`: two sides that reach each other, **both already listening**.
* `cases::*`: the cases as plain async functions taking a `Pair`, and
  `cases::local_pair()`, the in-process pair.
* `skipped`: re-export of `adam_core::testing::skipped`.
