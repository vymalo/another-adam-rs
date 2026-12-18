# notify-postgres: wiring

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

Run `notify.run(..)` in the same process as the `Runtime`, in every role: a worker-only process needs it to hear
signals, a front to hear events. [`adam-coder`](../../adam-coder/README.md) runs it as the host component `notify`.
