# notify-postgres: API

| Item | What |
|---|---|
| `PgNotify::new(pool, pg, local)` | one per process. `pool` is the publisher's pool, `pg` the `PgConfig` the listener connects with (parse `DATABASE_URL` once, as `adam-service` does), `local` the `BroadcastSink` that receives the events of *other* processes (the one the A2A backend subscribes to) |
| `.with_channel_prefix(p)` | channels `{p}events`, `{p}signals`. Default `adam_`; `[a-z0-9_]`, at most 40, not starting with a digit. Call first |
| `.event_sink()` | `PgEventSink` for `RuntimeBuilder::event_sink(..)`: local sink first, then `NOTIFY` |
| `.notifier()` | `PgNotifier` for `RuntimeBuilder::notifier(..)` |
| `.run(stop)` | drives publisher and listener until `stop` resolves. `Ok` only on stop |
| `.wait_listening()` | resolves once `LISTEN` is active on the current connection |
| `.local_only(bool)` | keep events local: no encoding, no outbox, no `NOTIFY`. Call first |
| `.statements_sent()` | `pg_notify` statements issued, a batch counting once |
| `MAX_PAYLOAD_BYTES` | 7,999 |
| `MAX_BATCH_ITEMS` | 32 items per `pg_notify` statement |
| `NotifyError` | `InvalidPrefix`, `InvalidLocalOnly` (`Invalid`); `AlreadyRunning` (`Internal`); `PoolClosed` (`Rejected`). `#[non_exhaustive]`, `Classify` |

**Breaking:** `new` gained the `pg` parameter.
