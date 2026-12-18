# SQLite store: API

- `SqliteStore::open(path)`: one file, WAL, `foreign_keys=ON`, a 5 s busy timeout, the process lock. `:memory:` is an
  in-memory database.
- `with_table_prefix(prefix)`: default `adam_`, only `[a-z0-9_]`, at most 40 characters. Two stores can share a file,
  and still share the one process lock.
- `path()`, `ping()` (`SELECT 1`), `SCHEMA_VERSION` (5).
- `trace_statements(counter)` counts the statements SQLite starts on this store (the B1 measurement). Another store in
  the process never counts into it.
- `create_run` and `commit_run` return the record with `state` `null`. `load_run`, `load_head`, `claim_due`,
  `open_run_for_conversation` and the listings return the head when `head_version == version` (or the state is the
  tombstone), else the whole state. `journal_put` returns the stored payload. `run_header` is one projected read.
- `keeps_blobs()` and `keeps_bodies()` are `true`. The crate passes `blob_conformance!`, `body_conformance!` and
  `worker_leases_conformance!`.

## Not supported

Several processes per file; signals across processes (`adam-service` gives a `LocalNotifier`); `JSONB` SQL (`state` is
text, so use SQLite's JSON functions); Windows and macOS (the lock is `flock`); TLS, roles and pools.
