# What it does not support

is not an integer in `0..=u32::MAX` is read as absent). `Store::activity` groups the open (`runnable` or `parked`)
runs of the named agents by it and answers `open_runs: Some(..)`, so the revision route has a real `openRuns`. The
upgrade asks `PRAGMA table_xinfo`, which lists generated columns (`table_info` hides them).

Time is truncated to milliseconds with `adam_core::truncate_ms` before it is written, as every
store does; a value before 1970 is floored, never rounded toward zero. Every JSON value goes
through `adam_core::storable` (a NUL becomes U+FFFD).

## What it does not support

* **More than one process per file.** The lock refuses it; a deployment that needs replicas uses
  Postgres, MongoDB or the store service.
* **Signals across processes.** There is no `LISTEN`/`NOTIFY` equivalent: `adam-service` gives the
  runtime a `LocalNotifier`, and another process would have to poll. There is no other process.
* **`JSONB` SQL.** `state` is text: query it with SQLite's JSON functions, not PostgreSQL's.
* **Windows and macOS.** The lock is `flock`; the ticket scopes those platforms out.
* **A server's TLS, roles and pools.** There is no network, no credential and no pool.
