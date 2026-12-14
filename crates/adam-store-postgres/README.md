# adam-store-postgres

`adam_core::Store` on PostgreSQL 18 or later through `tokio-postgres`, pooled by `deadpool-postgres`
([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md),
decision 1: the driver changed, the schema and the statements did not), and — behind the `memory`
feature — the PostgreSQL L2 memory adapter `PgMemory` ([ADR
0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md),
slice M2b).

## Where it sits

An **adapter** of the store port in [`adam-core`](../adam-core/README.md),
checked by [`adam-store-testkit`](../adam-store-testkit/README.md). Nothing in
`adam-core` or `adam-runtime` names it; a binary chooses it at composition
time (for example [`adam-coder`](../../crates/adam-coder/README.md)). The `memory`
feature adds `PgMemory`, an adapter of the L2 [`Memory`](../adam-memory/README.md) port checked by
[`adam-memory-testkit`](../adam-memory-testkit/README.md); with the feature off the crate is the
store alone (the one table the feature needs is still in the schema, below). It also adds `PgEvidence`, an adapter of the L2
[`Evidence`](../adam-memory/README.md) port (ADR 0093 decision 3, ADR 0096): one table, `<prefix>memory_evidence`, keyed by the
scope, the promotion id and the L1 scope's label, holding each record as one `JSONB` document; `submit` is one call of the
function `<prefix>memory_evidence_submit` (the scope's advisory lock, the bound, an upsert) and `gather` filters on
`last_observed` in Rust, to the nanosecond. `PgEvidence::migrate` creates the table and the function idempotently; they are not
part of `PgStore::migrate` and do not move the schema version. `forget` is one call of `<prefix>memory_evidence_forget`: a tombstone row (`<prefix>memory_evidence_tombstone`) and the delete, under the lock `submit` takes.
`tests/evidence.rs` runs `evidence_conformance!` against it.

## API at a glance

* `PgStore::connect(url)`: a pool of `DEFAULT_POOL_SIZE` (16) connections; no environment variable is read here. The
  host (`adam-service`) reads `ADAM_DATABASE_*` and calls `from_settings`.
* `PgStore::connect_with_pool_size(url, n)`: the same with an explicit size (2 to 65535).
* `PgStore::connect_lazy(url)`: the same pool, opening no connection until first use, and `ping()` opens one.
* `PgStore::from_config(config, n)`: an already parsed [`adam-postgres`](../adam-postgres/README.md) `PgConfig`, opening no connection.
* `PgStore::from_settings(config, direct, &PoolSettings)`: the full contract: max and min connections, acquire, idle and lifetime
  timeouts, and `statement_timeout_ms`, applied as `SET LOCAL statement_timeout` in each transaction (never a start-up option, so a
  pooler keeps it; `0` adds nothing). `direct` is the database itself: `migrate()` takes its session advisory lock there. The
  minimum, idle timeout and lifetime are enforced by a task that holds the pool weakly (`adam_postgres::spawn_maintenance`).
  A cancelled statement is a transient error (`57014`); `migrate` is exempt. Needs a pooler with `max_prepared_statements` above 0
  ([ADR 0092](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0092-the-database-pool-is-the-hosts-setting-and-a-pooler-is-supported.md)).
* `PgStore::from_pool(pool)`: reuse your application's `deadpool_postgres::Pool`.
* `PgStore::with_table_prefix(prefix)`: table-name prefix (default `adam_`,
  only `[a-z0-9_]`, at most 40 characters).
* Schema version 15 adds the virtual generated column `<prefix>runs.replay_epoch` (ANR-1575, ADR 0076: the `epoch` of
  the run's head, else its state, else 0) and the function `<prefix>activity_epochs(agents)`, which counts the open runs
  by it. `Store::activity` answers `open_runs: Some(..)` from it.
* `PgStore::pool()`, `SCHEMA_VERSION` (15), `MIN_SERVER_VERSION_NUM` (`180000`: `migrate()` refuses an older server).
* `create_run` and `commit_run` return the record with `state` set to `null`: the caller supplied the
  state, and the state is the largest column, so a `RETURNING` that echoed it would parse it back on
  every transition. `load_run`, `load_head`, the claim, `open_run_for_conversation` and the listings
  answer the **contract document**, the virtual column `served`: the head when it is a JSON object
  and either `head_version == version` or the state is the JSON `null` tombstone, the whole `state`
  otherwise (ADR 0055, the contract release). `journal_put` returns the stored payload (the loop
  decodes the step's outcome from it).
* `run_header` is one statement over the primary key that selects the header columns and
  `lease_until`, never `state`: a reader that only needs the run's own bookkeeping (a cancel watch,
  a parent check) does not pay for the largest column.
* `load_head` is the same one-statement read as `load_run` (the `served` column), never a body row
  (`Runtime::view` is one `lease_until` + one `load_head`). `body_list` reads one
  generation in order; `gc_body` collects superseded generations older than its cutoff, never the one the run's head names (schema version 14, whatever `keep` it is given). **A `Store`
  wrapper must forward `load_head`** (as it must forward `keeps_bodies`, `body_list` and
  `gc_body`): the trait default calls the wrapper's `load_run`, so a view through a wrapper that
  does not delegate silently reads the whole state and loses the head. The wrappers in
  [`adam-store-testkit`](../adam-store-testkit/README.md) forward them.
* `commit_run` writes the head, the body rows and the blob references **in the same transaction as
  the version CAS**, in one function call (the run row is locked `FOR NO KEY UPDATE` first). It sends only
  the body rows after the length this store last saw for the run (a hint the function verifies).
* The `Store` implementation: call `migrate()` once at boot (idempotent, safe
  from every replica). On a schema that is already current it runs no DDL and takes no table
  lock, so a start cannot deadlock with live traffic (see "Schema version 3").

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};

let store = adam_store_postgres::PgStore::connect(&url).await?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```

Tables are `<prefix>runs` (state as `JSONB`), `<prefix>journal` (primary key
`(run_id, seq)`, `ON DELETE CASCADE`; `signature TEXT` holds the runtime's `adam-step/v1` signature
of the entry, nullable, schema version 11: see below), `<prefix>push` (the A2A push-notification configs, primary
key `(run_id, id)`, `ON DELETE CASCADE`, schema version 3; a partial index on
`(agent, next_attempt_at)` for active configs is the claim scan; `config` holds the webhook
credentials as the client gave them), `<prefix>blob` and `<prefix>run_blob` (file bytes out of a
run, schema version 5 part 1: see below), `<prefix>memory_lesson` (the L2 memory's lessons, schema
version 10: see below) and `<prefix>meta`. Claiming is
`FOR UPDATE SKIP LOCKED`, and it leaves out the runs the caller says it is stepping (`AND id <> ALL($busy)`,
see [`adam-core`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#runs-the-caller-is-stepping)); one open run per conversation is a partial unique
index. No transaction is held open while agent code runs. `JSONB` cannot hold
`\u0000`: the adapter replaces it with U+FFFD before it writes
(`adam_core::storable`), as every adapter does, so a state or a journal payload is
the same value in every backend ([ADR 0051](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0051-a-nul-is-stored-as-the-replacement-character.md)).
The guarantee table is in the [store adapters reference](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).

Time columns (`wake_at`, `sched_at`, `lease_until`, `created_at`, `updated_at`, `recorded_at` and
the push scheduling fields) are `TIMESTAMPTZ`. `adam_core::time::Timestamp` is a `jiff::Timestamp`
newtype, and `postgres-types`' `with-jiff-0_2` feature binds it natively: microseconds since 2000,
the same bytes chrono wrote ([ADR 0057](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0057-time-is-jiff-with-the-bytes-chrono-wrote.md)).
There is no bridge type: the store converts at the edge (`t.0` to bind, `Timestamp(at)` to read).

## Pool

`connect` builds a pool of 16 (`from_settings` takes the host's numbers, 2 to 65535) and
`connect_with_pool_size` from its argument; `from_pool` uses the pool you pass. The pool is **per
process**: N replicas open up to N × the size against one server. **One is refused, not accepted**:
a one-connection pool serializes every store call behind whichever query is running, and a
migration holds its connection for the length of the schema check, so a healthy process could not
answer. The `adam-notify-postgres` listener now opens its own connection and does not take one from
the pool, but the floor stays: two is one for a long statement and one for everything else, and the
default leaves room for concurrency. A value that is not an integer in range fails the connect with
`InvalidInput`; it never falls back to 16 silently.

## Schema version 3: the push table

`migrate()` also creates the index `ListTasks` reads runs by (schema version 4's `<prefix>runs_list_status`: `(agent, conversation_id COLLATE "C", updated_at DESC, id DESC) INCLUDE (status)`; a conversation prefix is a range over it plus an exact `starts_with`, and the status filter is answered from the index, not the heap). It creates `<prefix>push` and its index **before** the statements that lock `runs`
exclusively, so a migration takes its locks in the order a `push_put` does and the two cannot
deadlock (found by the conformance suite, whose cases all migrate). Claiming push configs is
`FOR UPDATE SKIP LOCKED` in one statement, progress is `UPDATE .. WHERE version = $expected`, and
putting an id again is `INSERT .. ON CONFLICT DO UPDATE` that bumps the version.

## Tests: behind a transaction-mode pooler (ADR 0092)

`tests/pooler.rs` runs the store, blob, body and activity conformance suites on a store whose pool reaches the server only through PgBouncer.
The pooler is 1.21 or later, in `pool_mode = transaction`, with `max_prepared_statements` above 0. `direct` is the server, and a statement timeout is set. The test also migrates twice.
It needs `ADAM_TEST_POSTGRES_URL` and `ADAM_TEST_POOLER_URL`, and fails instead of skipping under `ADAM_TEST_REQUIRE_DB=1`. `sh tools/check-pooler.sh` starts
the pooler and runs it; the `postgres-pooler` CI job calls that script. With `max_prepared_statements = 0` the suites fail, so the check does depend on the pooler's setting.

## Tests: wire faults and kills (ADR 0095, T3b)

`tests/stronger_proxy_faults.rs` (a toxiproxy between the store and the database: a request cut, a reply cut, a reply cut at every offset of a commit, a stall) and
`tests/stronger_kills.rs` (the database container killed after acknowledged commits, `pg_terminate_backend` of a backend that waits on a row lock, a statement
cancelled by `statement_timeout`, a client process killed mid-commit), both behind the feature `stronger`. They skip without `ADAM_TEST_TOXIPROXY_URL` and
`ADAM_TEST_POSTGRES_CONTAINER` (and fail under `ADAM_TEST_REQUIRE_TOXIPROXY=1`); `sh tools/stronger-tests.sh --only faults` runs them. Observed: after a backend is
terminated the pool may hand out its closed connection **once**, so the first call fails with a retryable error and the retry works (`RecyclingMethod::Fast`).

## Tests: the memory model and races (ADR 0095, T6)

`tests/stronger_memory.rs` (feature `stronger`, which now also enables `memory`) plays random sequences of `PgMemory` against the reference model of
`Memory` and starts 32 writers on two handles of four connections each: the audience limit, the last free slot between a new lesson and a revival, a retried record,
a record against a retire, concurrent retirements and two scopes. `sh tools/stronger-tests.sh --only postgres` runs it with the seed it prints.

## See also

[`adam-store-mongodb`](../adam-store-mongodb/README.md), the other adapter;
[`adam-error`](../adam-error/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md):

- [Schema version 4: the listing index covers the status filter, online](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-4-the-listing-index-covers-the-status-filter-online)
- [Schema version 5, part 1: file bytes out of the run](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-5-part-1-file-bytes-out-of-the-run)
- [Schema version 5, part 2 (schema version 6): the head and the body](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-5-part-2-schema-version-6-the-head-and-the-body)
- [Schema version 7: the functions, and PostgreSQL 18](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-7-the-functions-and-postgresql-18)
- [Schema version 8: the served document is a column](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-8-the-served-document-is-a-column)
- [Schema version 9: the claim is a function](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-9-the-claim-is-a-function)
- [Schema version 10: the L2 memory's lessons (feature `memory`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-10-the-l2-memorys-lessons-feature-memory)
- [Schema version 11: the journal's signature](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-11-the-journals-signature)
- [Schema version 12: the commit, the journal append and `sched_at` are functions; the write key](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-12-the-commit-the-journal-append-and-sched_at-are-functions-the-write-key)
- [Schema version 13: every operation is one function call](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-13-every-operation-is-one-function-call)
- [The pgmq write path (feature `pgmq`, off by default)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#the-pgmq-write-path-feature-pgmq-off-by-default)
- [Schema version and the owner column](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#schema-version-and-the-owner-column)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#errors)
- [TLS](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#tls)
- [Properties against the reference model](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#properties-against-the-reference-model)
- [Performance budgets](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#performance-budgets)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md#tests)
