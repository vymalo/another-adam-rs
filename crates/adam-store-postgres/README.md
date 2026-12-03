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
time (for example [`adam-coder`](../../bin/adam-coder/README.md)). The `memory`
feature adds `PgMemory`, an adapter of the L2 [`Memory`](../adam-memory/README.md) port checked by
[`adam-memory-testkit`](../adam-memory-testkit/README.md); with the feature off the crate is the
store alone (the one table the feature needs is still in the schema, below).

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
* `PgStore::pool()`, `SCHEMA_VERSION` (13), `MIN_SERVER_VERSION_NUM` (`180000`: `migrate()` refuses an older server).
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
  generation in order; `gc_body` collects superseded generations older than its cutoff. **A `Store`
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
see [`adam-core`](../adam-core/README.md#runs-the-caller-is-stepping)); one open run per conversation is a partial unique
index. No transaction is held open while agent code runs. `JSONB` cannot hold
`\u0000`: the adapter replaces it with U+FFFD before it writes
(`adam_core::storable`), as every adapter does, so a state or a journal payload is
the same value in every backend ([ADR 0051](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0051-a-nul-is-stored-as-the-replacement-character.md)).
The guarantee table is in the [store adapters reference](../../docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).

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

## Schema version 4: the listing index covers the status filter, online

The listing index is now `<prefix>runs_list_status`: the same keys as version 3's
`<prefix>runs_list`, with `INCLUDE (status)`, so the status filter is answered without a heap fetch.
A page is still ordered across the conversations of a prefix (that sort remains); the index keeps
the filtered-out rows out of it and out of the fetch. A **fresh** database gets the index in the
migration transaction, on an empty table.

A **version 3** database gets it from a step that runs *before* the migration transaction, because a
concurrent statement cannot run inside one. `CREATE INDEX CONCURRENTLY` builds the new index beside
the old one; only when it is valid does `DROP INDEX CONCURRENTLY` remove the version 3 index. Both
take `ShareUpdateExclusiveLock`, which reads and writes do not conflict with, so `runs` stays
readable and writable for the whole build. (The non-concurrent pair held `AccessExclusiveLock` for
the drop and `ShareLock` for the build inside the transaction, and every query queued behind the
build.) The step is idempotent: `IF NOT EXISTS` and a validity check (an INVALID index left by a
failed build is dropped and rebuilt) make a crash between the statements re-run cleanly, and the old
index is dropped only after the new one is valid, so a listing always has one. A query does not name
an index, and the new one has the same key columns, so a process of an older release keeps using it
across a rolling upgrade. The upgrade still runs the version 2 `ALTER TABLE .. ADD COLUMN IF NOT
EXISTS owner`, which takes `AccessExclusiveLock` for the moment it takes to see the column exists;
the long part, the index build, no longer does.

A start on a current schema runs **no DDL**. Before opening its transaction `migrate()` takes a
session-level advisory lock on one connection, checks that the meta table exists (`to_regclass`) and
reads `schema_version`; at `SCHEMA_VERSION` or above (an older binary on a newer database counts) it
closes that connection (which releases the lock) and returns. This matters because even a no-op
`ALTER TABLE .. ADD COLUMN IF NOT EXISTS` takes `AccessExclusiveLock` and `CREATE INDEX IF NOT
EXISTS` takes `ShareLock`, and clients lock `push` and `runs` in both orders (`push_put`: push, then
the run; a purge: runs, then the cascaded push rows), so a start beside live traffic deadlocked, and
every restart took an exclusive lock on `runs`. Only an older or missing schema runs the statements.
The migration connection is always closed rather than pooled, so the session lock cannot outlive it.

## Schema version 5, part 1: file bytes out of the run

`<prefix>blob` is global and content-addressed: `digest` (64 lower-case hex, a SHA-256) is the
primary key, `bytes` is `BYTEA`, `size` is checked against `octet_length(bytes)`, and `created_at`
feeds the GC index `<prefix>blob_gc`. `<prefix>run_blob` is the append-only set of digests one run
references (`(run_id, digest)`, `ON DELETE CASCADE`, index `<prefix>run_blob_digest` for the GC's
"does any run still name this digest"). `put_blob` is `INSERT .. ON CONFLICT (digest) DO NOTHING`
(a retried put writes nothing), and a commit writes its references **in the same transaction as the
CAS**: a commit that loses the version check writes none.

A version 4 database upgrades through `upgrade_blobs`, its own step gated on `stored == Some(4)`,
run after the listing-index step. It is metadata-only: two new tables, their indexes and a foreign
key from a table that is empty on a version 4 database, so no row of `runs` is rewritten. A version
4 start does not re-check the version 4 listing index. A version 3 (or older) database runs the
listing-index step and gets the blob tables from the migration transaction that follows; the blob
step itself only runs from version 4.

`blob_stored(id)` is one `SELECT EXISTS` on the digest: the runtime checks it before it re-sends a
file's bytes, so a file an earlier commit uploaded is uploaded once. `purge_finished` sweeps
unreferenced blobs written before its cutoff in the same call (the run's references cascaded away),
and `purge_blobs(before)` is the explicit knob for a host that reclaims bytes without purging runs. A blob a surviving run references is kept, however old it is.

`RunUpdate` gained the public field `blobs` — a delta the store unions; a commit that names none
keeps the earlier ones — so **a hand-built `RunUpdate { .. }` literal stops compiling**: add
`blobs: Vec::new()` or use `RunUpdate::new(..)`/`.blobs(..)`. The four blob methods are
**defaulted** on `Store`, so a store of your own that keeps no blobs still compiles and behaves as
before.

## Schema version 5, part 2 (schema version 6): the head and the body

`<prefix>runs.head` is the v5 head and `<prefix>runs.head_version` the version it was written at;
`<prefix>body` is one row per transcript message, keyed `(run_id, generation, idx)`, with the
`writer` and `written_at` the duplicate rule needs, `ON DELETE CASCADE`. `SCHEMA_VERSION` is 6. The
upgrade from a version 5 database is its own step gated on `stored < 6` (not on the blob step: a
database stamped 5 already has the blob tables but no head or body) and is metadata-only: two
nullable columns and one table.

The contract release reads the same document from `load_run`, `load_head`, `claim_due`,
`open_run_for_conversation` and `list_runs` (since schema version 8 the `served` column, before it a
`CASE` each read repeated): the head when it is current, the whole state otherwise. `commit_run` with a head, a body or blob references is **one transaction**: the run row is locked
`FOR UPDATE`, the version is checked, the rows after the head's `len` are inserted
(`INSERT .. SELECT unnest(..) ON CONFLICT DO NOTHING`), the slots another writer owns are read
(an identical message is adopted; one older than the 5-minute orphan grace is collected and the
insert retried once; a live attempt's differing row is a `Conflict`), the refs are inserted, the CAS
runs, and the commit ends. The head's `body` is patched to the resolved `{generation, len}`. The
superseded generation is collected after the CAS, an hour of grace. A commit that loses writes
nothing (the transaction rolls back), so a loser cannot poison the next append. Every read serves the head when it is current; a head behind the version is not corrupt: the state
is served when it is the v4 envelope a v4 commit wrote (and the next split rewrites the head), and
the head is served when the state is the tombstone (a run a pre-S3 process failed).

## Schema version 7: the functions, and PostgreSQL 18

[ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md) moves the
store's rules into database functions, slice by slice. Slice P0 built the step they arrive in and
the floor, and created no function (slice P2 adds the first, [below](#schema-version-9-the-claim-is-a-function)):

* **The floor.** `migrate()` reads `server_version_num` first and refuses a server older than 18.0
  (`MIN_SERVER_VERSION_NUM`) with `StoreError::InvalidInput`, class `Invalid`, so a binary exits 78.
  The check runs before the advisory lock and before any DDL: a refused database holds nothing new.
  PostgreSQL 12 to 17, supported until this release, must be upgraded before it.
* **The step.** The functions are statements of the migration transaction, after every table they
  name and before the version row, each sent whole by `batch_execute` (one simple-protocol message,
  so a `BEGIN ATOMIC` body is parsed by the server and never split on `;`). Each is
  `CREATE OR REPLACE FUNCTION <prefix><name>`. A start on a current schema still runs no DDL, so a
  slice that adds, changes or drops a function **bumps `SCHEMA_VERSION`** (P0 is 7, the next is 8),
  and a function whose contract changes gets a new name, the old one dropped a release later.
  A version 6 database gets version 7 from the same migration transaction; nothing is rewritten.
* **The refusals.** A function refuses with one of adam's own SQLSTATEs, `AD001` to `AD004`; their
  classes are the table in [`adam-postgres`](../adam-postgres/README.md#adams-own-sqlstates), and the
  store builds the `StoreError` of each (below, *Errors*). The claim raises none.

## Schema version 8: the served document is a column

Slice P1 of ADR 0082 (decision 12) writes the rule of which document a read serves **once, beside
the data**: `<prefix>runs.served` is a virtual generated column,

```sql
served JSONB GENERATED ALWAYS AS (
  CASE WHEN jsonb_typeof(head) = 'object'
            AND (head_version = version OR state = 'null'::jsonb)
       THEN head ELSE state END) VIRTUAL
```

and `load_run`, `load_head`, the claim, `open_run_for_conversation` and `list_runs` select it,
inline, as plain statements. It is computed when it is read: it stores nothing, cannot be written,
and adding it rewrites no row (a version 7 database keeps its table file; `tests/migrate.rs` checks
the file node). It is one `ALTER TABLE .. ADD COLUMN IF NOT EXISTS` at the end of the table
statements, for a fresh and an upgraded database alike, so both end with the same columns. A
process of the previous release never names the column, so a mixed fleet reads and writes as
before; this release needs it, so it reads only after `migrate()` (as every release that adds a
column). The column depends on `head`, `head_version`, `version` and `state`: a later migration
that alters one of them drops and recreates it in the same transaction. P1 creates no function.

**Changing the expression later.** `ADD COLUMN IF NOT EXISTS` never touches an existing column, so
editing the expression in the code would leave every version 8 database on the old one. A change
bumps `SCHEMA_VERSION` and adds `ALTER TABLE <prefix>runs ALTER COLUMN served SET EXPRESSION AS (..)`
to the migration; on a virtual column that rewrites no row (*verified 2026-11-27* on 18.7: the file
node is unchanged and the new expression is served). `tests/migrate.rs` checks that the stored
expression (`pg_get_expr`) is the expected one after an upgrade.

## Schema version 9: the claim is a function

Slice P2 of ADR 0082 moves the claim into `<prefix>claim_due(agents, worker, pinned, busy, now,
until, max)`, a `LANGUAGE sql` function with a SQL-standard `BEGIN ATOMIC` body, so the database
parses and binds it when the migration creates it (a renamed column fails the migration, not a
claim). `claim_due` calls it as `SELECT .. FROM <prefix>claim_due($1, .. $7)`. The function:

* picks the runs of `agents` that are due (`sched_at <= now`), not in `busy` (the runs the caller is
  stepping) and whose lease is free or ended, in claim order (`sched_at`, `id`), at most `max`;
* locks them with `FOR UPDATE SKIP LOCKED`, so a claim never waits for a row another worker holds;
* sets `lease_owner` and `lease_until`; with `pinned`, only a run no worker owns or the worker owns is
  a candidate and the run is tied to the worker (`COALESCE` keeps an existing owner); without it the
  owner is not a candidate filter and keeps its value (the `UPDATE` writes it back unchanged);
* returns the claimed runs in claim order as the record a reader is served (the `served` column), so the
  Rust side no longer sorts.

Both times are arguments (ADR 0082, decision 2): the database's clock is never read. Renewal,
release, `lease_until` and the activity statements stay inline: each is one statement whose
condition is its `WHERE`. A start on a version 8 database creates the function and stamps 9; a
process of the earlier release keeps claiming with its own statement against the same rows, by the
same rules. The function reads `created_at`, `updated_at`, `status` and the other columns it
returns: a migration that alters one of them must drop and recreate it in the same transaction
(a test that alters one calls `support::drop_sql_functions` first).

## Schema version 10: the L2 memory's lessons (feature `memory`)

[ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)
slice M2b is the PostgreSQL adapter of `adam-memory`'s L2 `Memory` port, `PgMemory`, behind this
crate's `memory` feature. The table is `<prefix>memory_lesson` — one row per lesson, primary key
`(scope, audience, root_cause)`, `state` `proposed`/`active`/`retired`, `anchors` and `sources` as
`JSONB`, `created`/`updated`/`retired_at` as `TIMESTAMPTZ` — with the partial index
`<prefix>memory_lesson_active` on `(scope, audience, updated DESC, root_cause)` where
`state = 'active'`, the recall scan. **Every migration creates it, whatever the `memory` feature
says** (schema version 10 is bumped for it although the store alone never reads it): a binary built
without the feature that stamps version 10 must not leave a feature-enabled binary on a schema with
no table. `PgStore::migrate()` creates it; `PgMemory::migrate()` runs the same DDL alone, for a
process that migrates no store.

`PgMemory` mirrors the store's shape: `async connect(url, settings, scope)`, `from_pool(pool, settings,
scope)` (infallible: it builds no runtime), `with_table_prefix(prefix)`, `pool()`, `scope()` and
`async migrate()`. `connect` builds a [`DEFAULT_POOL_SIZE`](#pool) pool and opens a connection at once.
Its constructors and `migrate` answer `adam_core::StoreError` with the store's classes (a bad URL or
prefix is `InvalidInput`, class `Invalid`, never retried; an unreachable database is `Transient`); only
the port's `record`, `recall` and `retire` answer `MemoryError`. Timestamps are `TIMESTAMPTZ`, so they keep microseconds where the in-process
reference keeps nanoseconds: two writes less than a microsecond apart are ordered by root cause, the
port's stable tie-break. A `PgMemory` is
configured with one `MemoryScope` and every key and query carries it, so two scopes on one database
never see each other's lessons; its `record`, `recall` and `retire` have the in-process reference's
semantics exactly (the port's own preparation, the served-lesson bound, an upsert that keeps the
creation time, `active` lessons served the freshest first, a retirement kept for ever).

`adam_memory::Memory` is an async port (ADR 0093 decision 1), so a `PgMemory` awaits the pool and the
driver directly: it owns no runtime and has no blocking bridge (the owned runtime, `block_on` and
`block_in_place` of the synchronous port are gone), and it runs on whatever runtime awaits it. The
adapter is `Send + Sync + 'static` and holds no transaction open while caller code runs. **Breaking
for callers of ADR 0093 slice S1:** `connect` and `migrate` are `async`, `from_pool` returns `Self`.

## Schema version 11: the journal's signature

`<prefix>journal` gains `signature TEXT`, nullable: the runtime's signature of the entry
(`adam-step/v1`, [ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md) decision 2,
slice T3a-4). `journal_put` stores the string byte for byte and returns it; the adapter never signs
or checks. A fresh database gets the column in its `CREATE TABLE`; a version 10 one gets it from
`ALTER TABLE .. ADD COLUMN IF NOT EXISTS signature TEXT`, additive and metadata-only, so a journal
written before the feature replays with `None` and nothing is rewritten.

## Schema version 12: the commit, the journal append and `sched_at` are functions; the write key

Slices P3, P4 and P5 of [ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md)
and K1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md).
Three functions are created in the migration transaction, and `<prefix>runs` gains `last_write_key TEXT`
(nullable; `ADD COLUMN IF NOT EXISTS`, after `served`, so a fresh and an upgraded table end with the same
columns in the same order):

| Function | Form | What it is |
|---|---|---|
| `<prefix>sched_at(status, wake_at, updated_at)` | `LANGUAGE sql`, `IMMUTABLE` | when a run is due, the rule of `adam_core::store::sched_at`; the create statement (`$8` is the caller's clock) and the commit function both call it, so the Rust copy is no longer bound |
| `<prefix>journal_put(run, seq, name, ok, payload, signature, recorded_at)` | PL/pgSQL, `VOLATILE`, `SET search_path FROM CURRENT` | records a step once: the first writer of `(run, seq)` wins, a later one gets the winner's row (read by a second statement, so a fresh snapshot sees a commit that has just landed); a different name is `AD002` with the recorded name as `DETAIL`; the signature of schema version 11 is stored byte for byte |
| `<prefix>commit_run(..)` | PL/pgSQL, `VOLATILE`, `SET search_path FROM CURRENT` | one commit, one call: locks the run `FOR NO KEY UPDATE`, answers `missing`, `conflict` (with the winning version) or `replayed` (the write key matched) **before writing anything**, then plans and writes the body (adopts an identical foreign row, collects an orphan older than five minutes, `AD004` for a live different one, `AD003` for a slot still occupied, `AD001` for a row out of place), adds the blob references, updates the run, and collects the generations it superseded after one hour (best effort) |

A commit is now one statement from the client: `SELECT outcome, actual, <metadata> FROM
<prefix>commit_run($1 .. $14)`. Before it was one statement for a commit without parts, and `BEGIN`, a
context read, the body insert and check, the references, the `UPDATE`, `COMMIT` and a separate
collection for one with a head, a body or references (4 to 7). The head and the body are patched, the
generation is chosen and the rows after the head's `len` are written inside the function; the Rust side
binds the rows as two parallel arrays (`int[]`, `jsonb[]`), calls, and maps the outcome and the `AD`
codes. The row-equality of an adopted body row is `jsonb` equality, which treats `1` and `1.0` as equal
where the former Rust compared `serde_json::Value`s; the stored row was decoded from `jsonb` either way.

**The write key** (`RunUpdate::write_key`, see [`adam-core`](../adam-core/README.md#the-commits-write-key)):
the key of a run's last commit is stored in `last_write_key` (replaced by every commit, `NULL` when the
commit has none). A commit that finds the run at `expected + 1` with an equal key returns the run's
current metadata as the recorded result (the run has not moved since, or the version would be higher) and
writes nothing, not even the body rows or references it carries.

A process of the previous release keeps committing with its own statements against the same rows: the
new column is nullable and never read by it, and the rules are the same. A start on a version 11
database creates the functions and the column and stamps 12. The functions read `runs`, `body` and
`run_blob` columns: a migration that alters one drops and recreates the function in the same
transaction (decision 10 of ADR 0082). The inline `insert_run` statement calls `<prefix>sched_at`, so a
database must be migrated before a create (`tests/fixture.rs` inserts the old release's row by hand).

## Schema version 13: every operation is one function call

Slices R1, P6, P7, L1 and M1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md).
Every `Store` operation, reads included, is now **one** call of a function of the migration
(`SELECT .. FROM <prefix>name($1 ..)`), and `PgMemory`'s three calls are functions too. The Rust side binds the
parameters, calls, and maps the columns and the `AD` codes; it holds no SQL logic. No table changes.

| Function | Form | What it is |
|---|---|---|
| `load_run`, `load_head`, `run_header`, `open_run`, `journal_get`, `journal_list`, `body_list`, `push_list`, `activity` | `LANGUAGE sql`, `BEGIN ATOMIC`, `STABLE` | the reads, naming every column they return |
| `lease_until`, `blob_stored`, `get_blob`, `count_runs_prefix`, `count_runs_exact` | `LANGUAGE sql`, `RETURN`, `STABLE` | a scalar |
| `list_runs_prefix`, `list_runs_exact` | `LANGUAGE sql`, `STABLE` | `ListTasks`: two functions (a prefix is an index range and an exact `starts_with`, an exact scope one equality) so each keeps its own plan; the bound of a prefix is an argument |
| `create_run`, `push_put`, `put_blob` | `LANGUAGE sql`, `BEGIN ATOMIC` | one insert; a duplicate id or a second open run of a conversation is the server's unique violation, which the Rust side maps by the constraint; `put_blob` computes the size itself |
| `renew_lease`, `release_lease`, `push_delete` | `LANGUAGE sql`, `BEGIN ATOMIC` | one `UPDATE` or `DELETE` that names its owner; `renew_lease` also checks the expiry |
| `push_claim_due` (P6) | `LANGUAGE sql`, `BEGIN ATOMIC` | the claim of the push configurations: due, active, lease free, `FOR NO KEY UPDATE SKIP LOCKED`, leased, returned in claim order |
| `push_commit` (P6) | PL/pgSQL, `VOLATILE` | locks the configuration, answers `missing` or `conflict` (with the winning version) before writing, else updates and clears the lease; was an `UPDATE` and, on a miss, a second statement |
| `purge_finished` (P7) | PL/pgSQL, `VOLATILE` | one batch: finished runs of an agent, then the blobs no run references any more (the second delete must see the first's references gone); both counts back |
| `purge_blobs` (P7) | `LANGUAGE sql`, `BEGIN ATOMIC` | one batch of the blob sweep |
| `gc_body` (P7) | PL/pgSQL, `VOLATILE`, `SET search_path FROM CURRENT` | the body generations of a run other than the one kept; returns 0 without a lock when none is old enough, otherwise locks the run row first, then deletes |
| `memory_recall` | `LANGUAGE sql`, `STABLE` | the active lessons of an audience, freshest first |
| `memory_record`, `memory_retire` (M1) | PL/pgSQL, `VOLATILE` | take the audience's advisory lock, then **inside the one call** count what is served, refuse past the limit (`full`) and upsert; retire keeps `retired_at` of a retired lesson |

* **`commit_run` sends only the new rows.** It takes `in_body_from`, the index of the first row sent, and the arrays hold
  the rows from there. The store keeps a small bounded map of each run's last known body length (learnt from its own
  commits and from the heads it serves); the function computes the real start under the run's lock and answers
  `need_rows` (nothing written) when the hint was too high, and the store sends again from the start it names. A
  missing or low hint costs bytes, never correctness; a cold store sends the whole transcript once.
* **The sweep loop stays in Rust** (ADR 0082 decision 6): a procedure that commits between batches cannot run inside the
  transaction the statement timeout opens, and `tests/purge.rs` shows both sides. A purge is one call per batch of
  500 runs (and 500 blobs) instead of two statements.
* **The locks** (L1): a write to a run locks the run row first, `FOR NO KEY UPDATE`; a journal append takes `FOR KEY SHARE`
  (the run must exist; it blocks neither a commit nor another append); a write to a push configuration locks that row;
  every claim is `SKIP LOCKED`; a lease call is one `UPDATE` that names its owner. `tests/concurrency.rs` holds each.
* A migration that alters a column these functions name drops and recreates them: a test that alters one calls
  `support::drop_sql_functions` first. The old, never released version 12 signature of `commit_run` is dropped by the
  migration.

## The pgmq write path (feature `pgmq`, off by default)

[ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md) decision 3, slice
Q1. `PgStore::with_write_path(WritePath::Queue)` (the host reads `ADAM_STORE_WRITE_PATH=direct|queue`, `direct` by default; this
crate reads no variable) sends **the commit and the journal append** as messages on N [pgmq](https://github.com/pgmq/pgmq) queues
(`<prefix>w0` to `<prefix>wN-1`, N from `WriteQueueSettings::queues`, 4 by default, chosen by a hash of the run id). The other
writes (`create_run`, the lease calls, the push configuration, the purge, the blobs) and every read stay direct.

* **A consumer** per queue in each store process reads one message, and **in one transaction** takes an advisory lock on the
  message's key, calls **the same function** the direct path calls (`commit_run`, `journal_put`), writes the outcome (the
  function's row, or the refusal it raised) into `<prefix>write_result` and archives the message. A message whose key already has
  an answer is only archived. A failure that is not a refusal commits only the read (its
  `read_ct` and visibility timeout), so the message is tried again later; after five reads the failure is recorded as the answer
  (class `Internal`), so a poison message cannot hold a caller for ever.
* **The caller** sends and polls its result row (2 ms, doubling to 50 ms; a consumer of the same process wakes it at once; a
  notification is never the truth). A wait past `WriteQueueSettings::wait_timeout` (30 s) is an **ambiguous** `Transient` error:
  the write may still land. Retry with the same write key; the function answers the recorded result (`replayed`).
* **What keeps the order is the function**, not the queue: it takes the run's row lock, compares the version and honours the write
  key. A second consumer, a duplicate message, a redelivery or a writer that bypasses the queue cannot apply twice.
* **Fail closed.** `with_write_path(Queue)` without the feature is `InvalidInput` (the host exits 78), and `migrate()` in queue mode
  is `InvalidInput` when pgmq is not in the database (`pgmq.send`, `read`, `archive` and `create` must exist): the deployment
  installs pgmq (its extension, which needs a shared library, or `pgmq-extension/sql/pgmq.sql` as plain SQL, which does not). A
  queued write on a store that was not migrated is refused.
* **Schema.** The schema version stays 13: `migrate()` in queue mode, after the migration, creates `<prefix>write_result` (key,
  operation, run, result or error, creation time; rows older than an hour are deleted by the first consumer) and the queues, under an
  advisory lock, and starts the consumers. A direct store has exactly the schema it had.
* **Left direct, by design of this slice:** `create_run`, `claim_due`, the lease calls, the push calls, `purge_*`, the blob calls and
  `gc_body`. **Not built:** `LISTEN`/`NOTIFY` between processes (a caller in another process than the consumer polls at 50 ms).
* Public API: `WritePath`, `PgStore::with_write_path`, `write_path`, `with_write_queue(WriteQueueSettings)` and `write_queue_of(run)`
  (feature `pgmq`). **Not a breaking change** for implementers of `Store`; `PgStore` gains private fields.
* Tests: `tests/queue.rs` (12 cases: the fail-closed start, the answer equal to the direct path's, the refusals, sixteen committers
  and sixteen appenders, an ambiguous timeout and its retry, a consumer killed mid-write, two deliveries of one key); the whole
  `tests/conformance.rs` with `ADAM_STORE_WRITE_PATH=queue`. They need pgmq in `ADAM_TEST_POSTGRES_URL`'s database and skip
  without it unless `ADAM_TEST_REQUIRE_DB=1`; CI job `postgres-pgmq` installs pgmq 1.13.2 as plain SQL first.

## Schema version and the owner column

The owner column is schema version 2. Version 2 adds `<prefix>runs.owner TEXT`, the worker a pinned claim
(`ClaimScope::Pinned`, see [`adam-core`](../adam-core/README.md#claim-scope-and-the-run-owner))
tied the run to. `migrate()` runs `ALTER TABLE .. ADD COLUMN IF NOT EXISTS owner TEXT`, so a
database made by version 1 upgrades in place and keeps its runs (they have no owner), then raises
the `schema_version` row to 2. It never lowers it: a process of an older release that migrates
against a newer database leaves the number alone. The pinned claim adds
`AND (owner IS NULL OR owner = $worker)` to the claim's candidates and
`owner = COALESCE(owner, $worker)` to its `UPDATE` (both inside the claim function since version 9); `release_lease` does not touch `owner`. The
`Any` claim has no owner filter and never writes `owner`. There is no index on `owner`: the `runs_due` partial
index does the range scan and the owner is a filter on those rows.

## Errors

Failures are `adam_core::StoreError` (see [`adam-core`](../adam-core/README.md#errors)
and [`adam-error`](../adam-error/README.md)). A driver error becomes
`StoreError::Backend { class, source }`, with the `tokio_postgres::Error` as the source
and this adapter's choice of class ([`adam-postgres`](../adam-postgres/README.md) owns the mapping):

| Driver error | Class |
|---|---|
| I/O, TLS, a closed connection, a pool wait timeout or a closed pool | `Transient` |
| database error with SQLSTATE class `08` or `53`, or `40001`, `40P01`, `57P01`, `57P02`, `57P03` | `Transient` |
| a value or column that cannot be decoded, a missing column | `Corrupt` |
| a bad connection string, a missing certificate file, a server older than PostgreSQL 18 (at `migrate()`) | `Invalid` |
| any other database error (a rejected statement) and anything else | `Internal` |

adam's own SQLSTATEs (ADR 0082, decision 4; the table is `adam_postgres::AdamSqlState`), raised by
the store's functions, become these variants; a code that reaches `classify` without its call's
context keeps the class of the table:

| SQLSTATE | `StoreError` | Class |
|---|---|---|
| `AD001` | `InvalidInput` (the error's message) | `Invalid` |
| `AD002` | `NonDeterminism`, the recorded step's name from the error's `DETAIL` | `Corrupt` |
| `AD003` | `Corrupt` (the error's message) | `Corrupt` |
| `AD004` | `Conflict`, the version unchanged | `Conflict` |

One documented change from the `sqlx` mapping: `sqlx`'s `Protocol` and `WorkerCrashed` were
`Transient`; `tokio-postgres` has no equivalent, so what is not a database error, a closed
connection or an I/O/TLS failure is `Internal`.

A poisoned row is therefore `Corrupt`, not retryable and alerting, so the
runtime fails that run instead of re-leasing it for ever. The adapter's own
checks are `InvalidInput` (an integer above `i64::MAX`, a bad table prefix) and `Corrupt` (an unknown status, a negative version or `seq`, a
journal entry that vanished). *Unverified:* the SQLSTATE codes are from the
PostgreSQL manual's error-code appendix, recalled from memory, not re-checked.

## TLS

The only Cargo features are `memory` and `pgmq` (above): TLS is always `rustls` on `aws-lc-rs`, and `DATABASE_URL` chooses the
mode (`sslmode`, `sslrootcert`, `sslcert`, `sslkey`; see
[`adam-postgres`](../adam-postgres/README.md#tls)). The old `tls-rustls`/`tls-native-tls` features
are gone with `sqlx`; a consumer that set them must remove the line.

## Properties against the reference model

Feature `stronger` (off by default) builds `tests/stronger_properties.rs`: `adam_store_testkit::store_properties!`, random sequences of operations compared with the reference model ([ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md), slice T1). Run it with `cargo test -p adam-store-postgres --features stronger --test stronger_properties`; `ADAM_TEST_SEED`, `ADAM_TEST_CASES` and `ADAM_TEST_MAX_OPS` are described in the [testkit README](../adam-store-testkit/README.md). Slice T2 adds `tests/stronger_races.rs`: `adam_store_testkit::store_races!`, 32 workers per case on two store handles (two pools of four connections); run it with `cargo nextest run -p adam-store-postgres --features stronger -E 'binary(stronger_races)'` (`ADAM_TEST_RACE_WORKERS`, `ADAM_TEST_RACE_ROUNDS`). Slice T3a adds `tests/stronger_faults.rs`: `adam_store_testkit::store_faults!`, a fault at every store call of a scripted run in both modes (the call failed before it ran, or after, with its acknowledgement lost), the state compared with the model after each and the next call checked, and the property again under skewed clocks; run it with `cargo nextest run -p adam-store-postgres --features stronger -E 'binary(stronger_faults)'` (`ADAM_TEST_FAULT_SCRIPTS`, `ADAM_TEST_FAULT_MAX_OPS`, and the replay variables in the [testkit README](../adam-store-testkit/README.md)).

## Performance budgets

`tests/budgets.toml` (feature `stronger`, target `tests/stronger_budgets.rs`, [ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md), slice T4) is the gate over the B1 workload (`tests/b1/mod.rs`, which `tests/baseline.rs` also prints): per operation, `statements` (exact, read from `pg_stat_statements`) and `max_ratio` (`min(operation) / min(load_run)`; the workload runs twice, the better pass counts, red only when both exceed it; the p99 is reported, not gated). `ADAM_TEST_BUDGETS=statements` gates statements only (`--quick`), `ADAM_B1_N` is the timed calls (500; 20 for statements only), `ADAM_B1_JSON` is where `b1.json` goes. The server must preload `pg_stat_statements` (`-c shared_preload_libraries=pg_stat_statements`); without it the target skips, and `ADAM_TEST_REQUIRE_PG_STAT=1` makes that a failure. Run it with `sh tools/stronger-tests.sh --only budgets`; nextest runs it alone (`threads-required`), because it counts the whole database's statements. Add a `memory` operation's budget only with `requires = "memory"` (the target is built with `--features stronger,memory` by the script).

## Tests

`tests/conformance.rs` runs the shared suite against a real server.
`tests/errors.rs` checks the classes: an undecodable row is `Corrupt` and not
retryable, a unique violation stays `AlreadyExists`, a lost connection and a
serialization failure are `Transient`, a bad statement is `Internal` (needs the
server), and an unreachable server is `Transient` (offline).
`tests/fixtures/schema-v5.sql` is the schema exactly as the `sqlx` build emitted it: `tests/fixture.rs`
applies it with `batch_execute`, opens the store and takes a create/load round trip with **no
migration**, then migrates to the current version and commits a head and a body. `tests/fixtures/schema-v13.sql` is the
current schema; a unit test (`the_statements_equal_the_version_13_fixture`) compares the live
statements with it whitespace-normalised, so they cannot drift; `ADAM_WRITE_FIXTURE=1` regenerates it.
The fixture is named for its version: a change to a statement, a function's included, without a bump
of `SCHEMA_VERSION` shows as an edit of a released version's file.
With the feature on, `tests/memory.rs` runs the async
[`memory_conformance!`](../adam-memory-testkit/README.md) (`#[tokio::test]` cases over an `async fn` factory) against `PgMemory` — the two-scope case on
one database included — and one explicit test that two scopes on one pool never see each other's
lessons; it reads `ADAM_TEST_POSTGRES_URL` through `adam_core::testing`, so `ADAM_TEST_REQUIRE_DB=1`
makes a missing URL a failure.
`tests/functions.rs` is ADR 0082's fresh-database test: it migrates a database of its own prefix,
compares the functions in `pg_proc` with its list `FUNCTIONS` (every function of the schema, `every_function_is_created_and_answers`; a slice that adds a
function adds it there with a call) and calls each; it also checks that the comparison reports an
unlisted and a missing function, that a version 6 database gets the functions, and that a version 8
database gets the claim function and claims through the store. A unit test
raises the floor above the server's own version and checks that `migrate()` is refused `Invalid`
with no object of the prefix left behind; `a_server_below_18_is_refused_before_any_ddl` does the same
against a real older server when `ADAM_TEST_POSTGRES_BELOW_FLOOR_URL` names one (CI runs none, so
it skips there).
`tests/commit_function.rs` checks what the `Store` trait cannot see: the key is stored with the commit and cleared by the next, a retried commit that carries a body and blobs writes nothing again, sixteen concurrent copies of one commit land once, and `sched_at` equals the core\'s rule for every status. `tests/baseline.rs` is **not a test**: B1 of ADR 0094 (its workload lives in `tests/b1/mod.rs`, shared with the budget gate above), an `#[ignore]`d measurement of every `Store` operation (statements the server executes per call, from `pg_stat_statements`, and p50/p99 latency over `ADAM_B1_N` calls, default 200); run `ADAM_TEST_POSTGRES_URL=.. cargo test -p adam-store-postgres --test baseline -- --ignored --nocapture`. It needs the module in `shared_preload_libraries` for the statement column (`n/a` without it).
`tests/concurrency.rs` (L1): sixteen commits of one version, one winner and no rows from the losers; sixteen claimers of one run, one owner; a claim that skips a locked run; a commit that waits at the run lock before it writes; the lock mode of every write function by a `NOWAIT` probe; a lease call that checks its owner; the same for the push commit and claim. `tests/purge.rs`: the batch functions, the loop, and why a committing procedure is not used. `tests/memory.rs` adds sixteen writers on one audience that stay within its limit. `tests/body_writers.rs` writes a foreign body row directly and proves the three resolutions (adopted,
collected after the orphan grace, `Conflict`), and `tests/head_view.rs` counts the calls
`Runtime::view` makes (one lease, one head, no body) and `Runtime::state`'s (one head, one body).
`tests/migrate.rs` builds a version 1 schema by hand with a legacy run, migrates it and checks the
column, the version row, the `memory_lesson` table of schema version 10, that the journal's columns end in the order a
fresh table has, that the run survived and that pinning works on it; it also checks that an
older release does not lower the version. A version 2 schema migrates to the current one and gets the
push table, a version 3 schema's `runs_list` is replaced by `runs_list_status` (valid, old one
gone), a version 4 schema gets the blob tables and keeps its runs, a version 7 schema gets the
virtual `served` column without a rewrite (the same columns as a fresh table, its runs served as
before), and a start on a current schema
finishes while another connection holds `ROW EXCLUSIVE` locks on `runs` and `push` (it runs no
DDL). A unit test
(`the_listing_index_upgrade_does_not_wait_for_live_traffic`) holds a writer's lock open and writes
beside the upgrade, which fails if the rebuild ever queues for `AccessExclusiveLock` again.
`tests/time.rs` proves the wire: a `TIMESTAMPTZ` is microseconds since 2000 (read as PostgreSQL's
own `i64`), a `NULL` stays `NULL`, an out-of-range value is `Corrupt`, and a sub-millisecond cutoff
keeps its microseconds. Unit tests in `src/lib.rs` cover the pool-size rule, the floor and the
variant of each `AD` code, and provoke real SQLSTATEs (PostgreSQL's and adam's) when the server
variable is set.

| Variable | Meaning |
|---|---|
| `ADAM_TEST_POSTGRES_URL` | server to test against; unset means the suite is skipped |
| `ADAM_TEST_TABLE_PREFIX` | table prefix of the test store (default `adam_test_`) |
| `ADAM_TEST_REQUIRE_DB` | `1`: an unset URL fails instead of skipping (CI sets it) |
| `ADAM_TEST_POSTGRES_BELOW_FLOOR_URL` | a server older than 18, for the refusal test; unset skips it, even under `ADAM_TEST_REQUIRE_DB` |

```sh
docker compose up -d   # from the repository root
ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
  cargo test -p adam-store-postgres
```

CI runs it against PostgreSQL 18, the floor, with MongoDB 5.0 and with 8.0 (`conformance` job in
`.github/workflows/ci.yml`; the image is pinned by tag and digest there).


`tests/baseline.rs` (`#[ignore]`d, B1 of ADR 0094): statements per operation (from `pg_stat_statements`, so the extension must be preloaded; `ADAM_B1_ASSERT=1` fails the run when an operation takes more than one) and latency (p50, p99, min) for every `Store` operation and the memory's three; `ADAM_B1_N` is the count. With the feature `pgmq` and `ADAM_STORE_WRITE_PATH=queue` the commit and the journal append go through the queue, to compare the two paths: `cargo test -p adam-store-postgres --features memory,pgmq --test baseline -- --ignored --nocapture`.

## See also

[`adam-store-mongodb`](../adam-store-mongodb/README.md), the other adapter;
[`adam-error`](../adam-error/README.md).
