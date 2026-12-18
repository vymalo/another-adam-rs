# Signals and events

A front and its workers in different processes share only the database. A worker would find a new run at its next poll. `adam-notify-postgres` closes the gaps over `LISTEN`/`NOTIFY` without changing who is right: every notification is a hint, and the run completes without the crate, only later. Each process has one `PgNotify` listening on `{prefix}events` and `{prefix}signals`. Its `PgEventSink` is the runtime's event sink, its `PgNotifier` the notifier.

![A run's start wakes a worker by NOTIFY. The worker's events return to the front. A cancel reaches the worker as a signal.](img/signals.svg)

* **Best effort.** `publish` and `emit` queue (1 024 items, then drop). A failed `pg_notify` drops its batch (up to `MAX_BATCH_ITEMS`, 32).
* **No echo.** Events carry the sender's id and the listener skips its own. Signals have no origin.
* **Size.** PostgreSQL rejects 8000 bytes or more, so nothing over 7 999 is sent. An oversize `Status` loses the tail of its detail, an oversize `Step` its input and output, any other event is dropped.
* **One connection** of its own, outside the pool: no transaction-mode pooler in front of it.
* **MongoDB has no equivalent** on a standalone `mongod`, so it polls.

## The listener

`listen_loop` (`crates/adam-notify-postgres/src/lib.rs`). A `Resync` tells subscribers notifications may be lost: the worker polls at once and re-reads the runs it steps.

![Listener states: connecting, listening, reconnecting, with backoff from 100 ms to 10 s.](img/listener-states.svg)
