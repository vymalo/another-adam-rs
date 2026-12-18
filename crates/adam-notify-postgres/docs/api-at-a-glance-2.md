# API at a glance (2)

| Item | What |
|---|---|
| `PgNotify::new(pool, pg, local)` | one per process; `pool` is the publisher's pool, `pg` the `adam_postgres::PgConfig` the listener connects with (parse `DATABASE_URL` once, as `adam-service` does), `local` the `BroadcastSink` the events of *other* processes are delivered to (the one the A2A backend subscribes to). **Breaking change**: the signature gained `pg` |
| `.with_channel_prefix(p)` | channels `{p}events`, `{p}signals`; default `adam_`; `[a-z0-9_]`, at most 40, not starting with a digit; call it first |
| `.event_sink()` -> `PgEventSink` | `RuntimeBuilder::event_sink(..)`: local sink first, then `NOTIFY` |
| `.notifier()` -> `PgNotifier` | `RuntimeBuilder::notifier(..)` |
| `.run(stop)` | drives the publisher and the listener until `stop` resolves; `Ok` only on stop |
| `.wait_listening()` | resolves once `LISTEN` is active on the current connection |
| `.local_only(bool)` | keep this process's events local: no encoding, no outbox, no `NOTIFY` (see *Features and environment*); call it first |
| `.statements_sent()` | how many `pg_notify` statements this instance issued, a batch counting once (tests, metrics) |
| `MAX_PAYLOAD_BYTES` | 7 999 |
| `MAX_BATCH_ITEMS` | 32: the most items one `pg_notify` statement carries |
