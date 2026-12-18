# Concepts: store and notifier

Part of [concepts](../concepts.md).

Everything durable goes through the `Store` trait: runs, journal, leases, push configs. Stores exist for PostgreSQL,
MongoDB, SQLite and memory; `adam-store-testkit` holds the suite every store must pass. A `Notifier` carries hints
between processes ("a run is due"). It is never the truth: polling and the store decide. `adam-notify-testkit` holds
its suite. Swapping either is a build-time choice.

See [ports and implementations](../../architecture/crosscutting/01-ports-of-the-core.md),
[the run store](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/architecture.md#data-the-run-store),
[signals and events](../../architecture/runtime/06-signals-and-events.md) and, to write a store,
[store adapters](../../reference/store-adapters.md).
