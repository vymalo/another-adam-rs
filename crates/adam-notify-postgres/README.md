# adam-notify-postgres

Run events and wake-up and cancel signals across processes, over PostgreSQL `LISTEN`/`NOTIFY`.

An **adapter** of two [`adam-runtime`](../adam-runtime/README.md) ports: `EventSink` (`PgEventSink`) and `Notifier`
(`PgNotifier`). It is its own crate so the store ([`adam-store-postgres`](../adam-store-postgres/README.md)) does not
depend on the runtime. It publishes over any `deadpool_postgres::Pool` (normally the store's) and listens on a
connection of its own from the same [`adam-postgres`](../adam-postgres/README.md) `PgConfig`, since a pooled client
never receives a notification. The suite is [`adam-notify-testkit`](../adam-notify-testkit/README.md).

![Events and signals between two processes](flow.svg)

**It is a latency optimisation, nothing more.** `NOTIFY` is at most once and not durable. Correctness rests on the
store's compare-and-swap, the workers' polling (which stays on) and the durable `Runtime::view`.

Without it, a worker finds a run another process started at its next poll (250 ms by default), and a cancel reaches a
step in another process at its next cancel poll (1 s). With it, both are immediate. MongoDB has no equivalent
([`adam-store-mongodb`](../adam-store-mongodb/README.md) polls).

## Pages

[Wiring](docs/wiring.md) · [API](docs/api.md) · [Channels and payloads](docs/payloads.md) ·
[Oversize events](docs/oversize.md) · [Guarantees](docs/guarantees.md)

Older sections: [last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-notify-postgres/README.md).
