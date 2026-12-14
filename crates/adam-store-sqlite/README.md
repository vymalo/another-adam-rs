# adam-store-sqlite

`adam_core::Store` on one SQLite file, for a test harness, a desktop or a client application that
has no database server ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md),
decisions 2 and 3; it builds [ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)
decision 3 in the main workspace).

## Where it sits

An **adapter** of the store port in [`adam-core`](../adam-core/README.md), checked by
[`adam-store-testkit`](../adam-store-testkit/README.md). Nothing in `adam-core` or `adam-runtime`
names it; [`adam-service`](../adam-service/README.md) picks it when `DATABASE_URL` is
`sqlite://<path>`.

## One file, one process

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};

let store = adam_store_sqlite::SqliteStore::open("/var/lib/adam/adam.sqlite")?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```

`open` takes an exclusive advisory lock on `<path>.lock` (an exclusive `flock`, named after the
file's real path so a symlink and its target share it), so a second process on the same file is
refused with `StoreError::InvalidInput` and a message that names the lock. The operating system
releases the lock when the process exits, **including a `SIGKILL`**; `migrate` then clears every
lease it finds, because the lock proves no other process is alive. A killed process's runs are
therefore claimable at once, without waiting for a lease to expire.

`sqlite://` with `ROLE=worker` or `ROLE=control-plane` is refused by `adam-service` (exit 78): a
split deployment needs a store several processes share. Use `ROLE=all`, Postgres, MongoDB or the
store service.

`SqliteStore::open(":memory:")` is supported for a test that wants no file; it has no lock and no
WAL, and is not durable.

## API at a glance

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

## Concurrency

Every call runs on a blocking thread (`tokio::task::spawn_blocking`) and takes the one connection
behind an awaited `tokio::sync::Mutex` (ADR 0101; locked on the runtime and moved owned into the blocking task), so the async runtime never waits on the file; one process has one writer, and
nothing needs serializing beyond that lock. A call that is one statement (a headless commit, a
create, a claim, a lease call, a journal append) runs on its own, atomic by itself; a commit that
writes body rows or blob references, and a purge, is one `BEGIN IMMEDIATE` transaction around two
or three statements, the blob references **after** the compare-and-set, so a commit refused as missing, stale or busy answers its own error and rolls back whole (the reference needs the run's row, and a commit to a run that is not there is `NotFound`, not a foreign-key error). SQLite has no `FOR UPDATE SKIP LOCKED`; one writer process does not need it.

## The rules are in the database

Schema version 4 ([ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md)
decision 8, [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
S1, S2, L2): the Rust layer binds parameters, calls one statement and maps rows and errors.

| Rule | Where |
|---|---|
| the served document (the head when current, else the state) | the view `<prefix>runs_served`, and the claim's `RETURNING` |
| `sched_at` from status, wake time and update time | triggers `<prefix>runs_sched_insert`, `_sched_update` |
| a version moves by exactly one | trigger `<prefix>runs_version_step` (`adam:version_step`) |
| a journal position holds one name | trigger `<prefix>journal_determinism` (`adam:nondeterminism`); a replay is `ON CONFLICT DO UPDATE .. RETURNING`, one statement |
| a body slot is taken from a dead attempt only (older than 5 minutes), an identical message is adopted | trigger `<prefix>body_slot` (`adam:body_conflict`) and one `INSERT .. ON CONFLICT` for all the rows |
| a superseded body generation is collected an hour after, by the commit that moves the head | trigger `<prefix>runs_gc_body` |
| a blob digest is lower-case hex | trigger `<prefix>blob_digest` (`adam:blob_digest`), and a `CHECK` on the length |
| a claim: choose, lease and return in one statement; a pinned run goes to its owner | `UPDATE .. WHERE id IN (SELECT .. LIMIT ?) RETURNING` |
| a purge | one `DELETE` of the runs (the foreign keys take their children), then the blob sweep |
| one open run per conversation, a configuration or an entry of no run | the partial unique index, the foreign keys |

A trigger refuses with `RAISE(ABORT, 'adam:<code>')`; the crate maps the code to a `StoreError`
(`NonDeterminism`, `Conflict` for a body slot) and any other to `InvalidInput`. A list of ids
(agents, busy runs, statuses, blob digests, body rows) is one JSON parameter read with `json_each`,
so a statement's text never changes with its arguments and **every statement is prepared once**
(`prepare_cached`, a cache of 512). What stays Rust, because SQLite has no procedures: the body
write's plan (which generation, from which row, the head's patch; `adam_core::store::head_body`),
the lease clearing at `migrate` (it rests on the file lock), the refusal of a newer schema, the NUL
rule and the clock; and the second statement of a refused write that must say who won (the lost
commit, the other name at a journal position, the id of a duplicate create).

A body row another attempt wrote is adopted when its message is the one this attempt would write,
taken over when it is older than the five-minute orphan grace, and a live different row is a
`Conflict`. `gc_body` and `purge_finished` collect the rest; `gc_body` never collects the generation the run's head names, whatever `keep` it is given.

## Schema and versions

The tables are the PostgreSQL ones with SQLite types: `<prefix>runs` (`state` and `head` are JSON
text, timestamps are whole milliseconds since the epoch), `<prefix>journal` (with `signature TEXT`,
the runtime's `adam-step/v1` signature of the entry, nullable, schema version 2), `<prefix>push`,
`<prefix>blob`, `<prefix>run_blob`, `<prefix>body` and `<prefix>meta`. One open run per
conversation is a partial unique index. A listing is a keyset page on `(updated_at, id)`.

`SCHEMA_VERSION` is in `<prefix>meta`. `migrate` is idempotent and refuses a file stamped with a
**newer** version (`StoreError::InvalidInput`, exit 78) instead of reading a schema this binary
does not know. It never lowers the stamp. Version 2 adds the journal's `signature` column
([ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md) decision 2): SQLite has no
`ADD COLUMN IF NOT EXISTS`, so the upgrade asks `PRAGMA table_info` and runs the `ALTER TABLE` only
when the column is missing; a fresh file gets it from its `CREATE TABLE`. Version 4 adds the view and the triggers above (a file of an earlier version gets them from
`migrate`, which drops and creates them whole; no row changes). Version 3 adds
`<prefix>runs.last_write_key TEXT`, the idempotency key of the run's last commit ([ADR
0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
K1, `RunUpdate::write_key`): a commit that carries the key the run's last commit carried, at the
next version, returns the recorded record and writes nothing. Both a fresh and an old file get it
from the same `ALTER TABLE`, so the columns end in the same order. Version 5 adds the virtual generated column
`<prefix>runs.replay_epoch` (ANR-1575, ADR 0076): the `epoch` of the run's head, else of its state, else 0 (a value that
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

## Errors

A driver error becomes `StoreError::Backend { class, source }` with the `rusqlite::Error` as its
source:

| Driver error | Class |
|---|---|
| `SQLITE_BUSY`, `SQLITE_LOCKED`, an interrupted operation, an I/O failure, a full disk, a schema change | `Transient` |
| `SQLITE_CORRUPT`, `SQLITE_NOTADB`, a type mismatch, a column that cannot be decoded | `Corrupt` |
| `SQLITE_READONLY`, `SQLITE_CANTOPEN`, a permission error | `Invalid` |
| a constraint this adapter did not map, a misuse, anything else | `Internal` |

The adapter's own refusals are `InvalidInput` (the lock, a newer schema, a bad prefix, a body index
that is not its position) and `Corrupt` (a file that is not a SQLite database, an unknown status, a
negative version, a row that vanished). A unique violation on a create is `AlreadyExists` or
`ConversationBusy`; a foreign-key violation is `NotFound`.

## Properties against the reference model

Feature `stronger` (off by default) builds `tests/stronger_properties.rs`: `adam_store_testkit::store_properties!`, random sequences of operations compared with the reference model ([ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md), slice T1). Run it with `cargo test -p adam-store-sqlite --features stronger --test stronger_properties` (no server needed); `ADAM_TEST_SEED`, `ADAM_TEST_CASES` and `ADAM_TEST_MAX_OPS` are described in the [testkit README](../adam-store-testkit/README.md). Slice T2 adds `tests/stronger_races.rs`: `adam_store_testkit::store_races!`, 32 workers per case on two store handles (one connection: the store refuses a second process on a file); run it with `cargo nextest run -p adam-store-sqlite --features stronger -E 'binary(stronger_races)'` (`ADAM_TEST_RACE_WORKERS`, `ADAM_TEST_RACE_ROUNDS`). Slice T3a adds `tests/stronger_faults.rs`: `adam_store_testkit::store_faults!`, a fault at every store call of a scripted run in both modes (the call failed before it ran, or after, with its acknowledgement lost), the state compared with the model after each and the next call checked, and the property again under skewed clocks; run it with `cargo nextest run -p adam-store-sqlite --features stronger -E 'binary(stronger_faults)'` (`ADAM_TEST_FAULT_SCRIPTS`, `ADAM_TEST_FAULT_MAX_OPS`, and the replay variables in the [testkit README](../adam-store-testkit/README.md)).

## Tests

* `tests/conformance.rs`: `store_conformance!`, `blob_conformance!`, `body_conformance!` and
  `worker_leases_conformance!`, each case on its own file under `CARGO_TARGET_TMPDIR` (no database
  server and no environment variable; the suite never skips).
* `tests/process.rs`: a second process is refused, and a child killed with `SIGKILL` leaves a run
  this process can claim at once after `migrate`.
* `tests/rules.rs`: each rule above on the file with raw SQL (so another writer meets it too) and
  through the store, a file of version 1, 2 and 3 upgrades, the statement budget per operation
  (`trace_statements`), and that every statement goes through the cache.
* `tests/baseline.rs` (`#[ignore]`d, B1): statements and latency per operation,
  `cargo test -p adam-store-sqlite --test baseline -- --ignored --nocapture`; `ADAM_B1_N` is the
  count.
* `tests/fts5.rs`: the spike for the local code index: the bundled SQLite has FTS5 (`ENABLE_FTS5`), ranked, prefix, column and snippet queries, the `trigram` tokenizer and a recent enough version. It holds the fact so a change of the workspace's SQLite that drops it fails here.
* `tests/schema.rs`: a file stamped with a newer schema is refused and left untouched, an older one
  upgrades, and a file that is not a SQLite database is `Corrupt`.

```sh
cargo test -p adam-store-sqlite
```

## See also

[`adam-store-postgres`](../adam-store-postgres/README.md) and
[`adam-store-mongodb`](../adam-store-mongodb/README.md), the shared adapters;
[`adam-store-testkit`](../adam-store-testkit/README.md); the [store adapters
reference](../../docs/reference/store-adapters.md).

## The `rusqlite` range

The crate accepts `rusqlite` `>=0.38, <0.42` (ADR 0053, amended 2026-12-01), so an application that also links Servo
(0.38) or CrateStack (0.41) has one `libsqlite3-sys`. This repository's lock is on 0.41.1; CI job
`sqlite-rusqlite-minimum` runs the tests on 0.38.0. By hand:

```sh
cargo update -p rusqlite --precise 0.38.0   # also moves libsqlite3-sys to 0.36; `git checkout Cargo.lock` afterwards
cargo test -p adam-store-sqlite --features stronger
```

`trace_v2` is the one call that differs between the ends of the range (see the ADR), so it goes through a `fn`
pointer and a thread-local counter. A change that uses a newer `rusqlite` API must keep both ends building.
