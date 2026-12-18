# API at a glance (3)

| `NotifyError` | `InvalidPrefix` and `InvalidLocalOnly` (`Invalid`), `AlreadyRunning` (`Internal`), `PoolClosed` (`Rejected`); `#[non_exhaustive]`, `Classify` |

```rust
use adam_runtime::{BroadcastSink, Runtime};
use adam_notify_postgres::PgNotify;

let events = BroadcastSink::default();            // the A2A backend subscribes to this
let pg = adam_postgres::PgConfig::parse(&database_url)?;     // once, shared with the store
let notify = PgNotify::new(store.pool().clone(), pg, events.clone());
let runtime = Runtime::builder(store)
    .event_sink(notify.event_sink())
    .notifier(notify.notifier())
    .build();
// next to the server and the worker, until shutdown:
// notify.run(shutdown_future).await?;
```

Run `notify.run(..)` in the same process as the `Runtime`, for every role. A
worker-only process needs it to hear signals; a front needs it to hear events.
[`adam-coder`](../../../crates/adam-coder/README.md) does exactly this: `serve` builds one `PgNotify`
on the store's pool and runs it as the host component `notify` in every role (see its
*Live events and wake-up across processes*).
