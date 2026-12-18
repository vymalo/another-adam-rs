# API at a glance (2)

* `SqliteStore::open(path)`: one file, WAL, `foreign_keys=ON`, a 5 s busy timeout, and the process
  lock. `:memory:` is an in-memory database.
* `with_table_prefix(prefix)`: table names prefixed (default `adam_`, only `[a-z0-9_]`, at most 40
  characters), so two stores can share a file (they still share the one process lock).
* `path()`: the file. `ping()`: `SELECT 1`. `SCHEMA_VERSION` (5). `trace_statements(counter)`: counts the statements SQLite starts on this store (the B1 measurement, below; another store in the process never counts into it).
* The `Store` implementation: `create_run` and `commit_run` return the record with `state` set to
  `null`; `load_run`, `load_head`, `claim_due`, `open_run_for_conversation` and the listings return
  the same document — the head when `head_version == version` (or when the state is the tombstone),
  the whole state otherwise; `journal_put` returns the stored payload. `run_header` is one projected
  read.
* `keeps_blobs()` and `keeps_bodies()` are `true`: the five blob methods, the three body methods
  and `release_worker_leases` are implemented, and the crate passes `blob_conformance!`,
  `body_conformance!` and `worker_leases_conformance!`.
