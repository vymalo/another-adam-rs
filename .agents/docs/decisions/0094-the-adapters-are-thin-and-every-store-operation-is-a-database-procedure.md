# 0094: the evidence, the survey and the gates

For people: [0094. The adapters are thin](../../../docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md),
which states the decisions. This page holds the survey (every operation of every adapter, with its `path:line`), the
facts with their sources, the gates, and what complicates the plan. It extends [0082's page](0082-the-sql-adapters-keep-their-rules-in-the-database.md)
and amends its decision 1.

Surveyed at `origin/main` `9ad5b053` on 2026-11-29. Line numbers are at that commit; re-read them before a slice.

## State at the survey: what 0082 has built

0082's people page says P0, P1, P2 are built and P3 to P7, S1, S2 are not. The code agrees:

| Slice | Status at `9ad5b053` | Evidence |
|---|---|---|
| P0, P1, P2 | built | `crates/adam-store-postgres/src/lib.rs:1034` (`claim_due_function` is the only function), the `served` column, floor 18 |
| P3 `sched_at` + headless commit | **not built** | `commit_run` at `:1755`, `commit_conflict` at `:2343` still Rust |
| P4 journal append | **not built** | `journal_put` at `:1845` |
| P5 commit with head, body, refs | **not built** | `commit_parts` `:2387`, `write_body` `:2511`, `plan_body` `:1406`, `finish_commit` `:2366` |
| P6 push claim and commit | **not built** | `push_claim_due` `:2109`, `push_commit` `:2142` |
| P7 purge, sweep, body collection | **not built** | `purge_finished` `:2200`, `sweep_blobs` `:2323`, `gc_body` `:2250` |
| S1, S2 SQLite | **not built** | `crates/adam-store-sqlite/src/lib.rs:327` (`migrate_statements`) holds no view or trigger of 0082's list |

`SCHEMA_VERSION` is **11** (`crates/adam-store-postgres/src/lib.rs:125`), not 9: version 10 is the memory lesson table
(ADR 0081; created in **every** migration whatever the `memory` feature says, `:729`, `:1041`), version 11 is the journal
signature column (`:997`, ADR 0068). The next slice is **12**. The 0082 page's talk of "P3 is 10" is out of date; the
fixture is `crates/adam-store-postgres/tests/fixtures/schema-v*.sql` (regenerated as 0082 step 5 says). The journal
function (P4) must carry the signature column.

## How to check a slice

1. A function's form follows decision 1: `LANGUAGE sql` (`STABLE` for a read, `VOLATILE` for a write) for plain SQL,
   PL/pgSQL `VOLATILE` with `SET search_path FROM CURRENT` for control flow, `RAISE` or a fresh snapshot. Never
   `SECURITY DEFINER`.
2. Each function is on the fresh-database list (`tests/functions.rs`), and the migration re-creates the whole list when a
   column under it changes (0082 decision 10).
3. Every moved rule is broken once on purpose (0082's mutation per slice, plus the mutations below), and the failing case
   is named in the pull request.
4. **The round-trip gate:** a counting wrapper (the MongoDB test `counted()` at `crates/adam-store-mongodb/src/lib.rs:2265`
   is the model) asserts the statements per operation: **1** for a PostgreSQL operation after R1, except where this page
   says otherwise. A test that fails when the count rises is the budget until 0095 sets budgets.
5. Gates: `cargo fmt --all --check`; both `cargo clippy` lines of `CLAUDE.md`; `ADAM_TEST_POSTGRES_URL=… ADAM_TEST_MONGODB_URI=…
   ADAM_TEST_REQUIRE_DB=1 cargo nextest run --workspace --locked --features …` (the line in `CLAUDE.md`);
   `cargo test -p adam-store-sqlite`; the pgmq path with `--features adam-store-postgres/pgmq` and a database that has pgmq;
   `node tools/docs-check/check-docs.mjs`.
6. **Measurement (B1):** one fixed database (the compose PostgreSQL 18.7), the same operations before (at `9ad5b053`) and
   after: statements per operation and latency p50 and p99 over a fixed count; the table goes in the pull request and here.
   Until then the cost of a call is *unverified*.

## The survey: `adam-store-postgres`, operation by operation

The form is the decision's: **built** (0082), **fn-sql** (`LANGUAGE sql`), **fn-plpgsql**, **Rust** (stays).

| Operation | Where | Today | After |
|---|---|---|---|
| `migrate` | `src/lib.rs:1673`, `:1629` | Rust: advisory locks, version gate, `CONCURRENTLY` | **Rust** (0082 decision 6) |
| `create_run` | `:1677` | inline `INSERT` | fn-sql (R1), calls `sched_at` (P3) |
| `load_run`, `load_head`, `run_header` | `:1707`, `:1722`, `:1739` | inline reads of `served` | fn-sql `STABLE` (R1) |
| `commit_run` | `:1755`, `:2343`, `:2366`, `:2387`, `:2511`, `:1406` | Rust control flow: context read, plan, body write, CAS, gc | fn-plpgsql (P3, P5, K1) |
| `open_run_for_conversation` | `:1808` | inline | fn-sql `STABLE` (R1) |
| `journal_get`, `journal_list` | `:1827`, `:1888` | inline | fn-sql `STABLE` (R1) |
| `journal_put` | `:1845` | insert, read the winner, compare | fn-plpgsql (P4), `AD002`, signature column |
| `claim_due` | `:1898`, `:1281` | function | **built** |
| `renew_lease`, `release_lease` | `:1941`, `:1961` | inline | fn-sql (R1) |
| `lease_until`, `activity` | `:1974`, `:1990` | inline | fn-sql `STABLE` (R1) |
| `list_runs`, `count_runs` | `:2011`, `:2040`, `list_sql` `:1329`, `count_sql` `:1346` | inline, built per scope | fn-sql `STABLE` (R1); the scope is an argument, the prefix bound stays an expression of the statement |
| `push_put`, `push_list`, `push_delete` | `:2061`, `:2086`, `:2096` | inline | fn-sql (R1) |
| `push_claim_due`, `push_commit` | `:2109`, `:2142` | Rust | fn-sql, fn-plpgsql (P6) |
| `purge_finished`, `purge_blobs` | `:2200`, `:2315`, `:2323` | Rust loop over batch statements | fn-sql batch each; loop in Rust until a procedure is proven (P7) |
| `body_list`, `gc_body` | `:2228`, `:2250` | inline | fn-sql (`gc_body`, P7; `body_list`, R1) |
| `put_blob`, `blob_stored`, `get_blob` | `:2272`, `:2287`, `:2300` | inline | fn-sql (R1); the size is `octet_length($2)` |
| `pool_numbers` | `:2636` | pool counters | **Rust** (not a store operation) |

**Locking review (L1), to do per function:** `claim_due` uses `FOR UPDATE SKIP LOCKED` today; a commit that changes no key
column should take `FOR NO KEY UPDATE`, so a journal or body insert (a foreign-key check takes a `KEY SHARE`) is not blocked
by it. Whether an `UPDATE` of a run takes `FOR NO KEY UPDATE` or `FOR UPDATE` implicitly depends on whether it changes a
column of a unique index; the runs table has the `open_key` partial unique index, so the review checks, by a test of
`pg_locks`, which mode each function takes. *Unverified* (the lock modes are *verified*, below; the implicit choice is not).

### K1: the write key

`commit_run` has no key: a commit that landed and whose acknowledgement was lost is retried by the runtime as a plain
commit at the old version, gets `Conflict` with `actual = expected + 1`, and cannot tell its own write from another's.
Design: `RunUpdate` gains `write_key: Option<WriteKey>` (a new field of a public struct: a break for any implementer or
caller that builds it by literal; the PR and `crates/adam-core/README.md` say so, Rule 2); the function stores the key of
the last commit on the run row (column `last_write_key`, `last_result_version`); a commit whose expected version is the
previous one and whose key equals the stored one returns the stored record as success. The runtime derives the key from
the attempt (ADR 0093's `AttemptId::for_call` is the model). The other writes need no new key (table below).

| Write | Natural key | A retry |
|---|---|---|
| `create_run` | run id; open key per conversation | `AlreadyExists` / `ConversationBusy` (as today) |
| `journal_put` | `(run, seq)` | the winner is returned; a different name is `NonDeterminism` |
| `put_blob` | digest | `ON CONFLICT DO NOTHING` |
| `push_put`, `push_delete` | `(run, id)` | upsert; delete is a no-op |
| `claim_due`, `renew_lease`, `release_lease` | lease owner and token | an owner's repeat is the same lease |
| `commit_run` | **none today** | **K1** |
| memory `record`, `retire` | `(scope, audience, root cause)` | upsert keeps creation time |
| evidence `submit` | `(promotion id, scope label)` (ADR 0093) | upsert |

## The survey: the pgmq path

Nothing in the repository mentions pgmq (`grep -rn pgmq` over `*.rs`, `*.toml`, `*.md`: no match at `9ad5b053`).
`crates/adam-store-postgres/Cargo.toml:11` has one feature, `memory`; `pgmq` is a second, off by default.

| Piece | Design |
|---|---|
| Queues | `<prefix>w0` to `<prefix>wN-1` (N a setting, default 4); `pgmq.create` at migrate; the queue is chosen by `hashtext(run id) % N`; the key of a message is the write key |
| Message | `{op, args, write_key, enqueued_at}`; args as the function takes them (the caller's clock is an argument, 0082 decision 2) |
| Producer | the `Store` method sends (`pgmq.send`) and waits for the result row of its key |
| Consumer | one task per queue per process; reads one message (`pgmq.read`, a visibility timeout longer than the statement timeout), then **one transaction**: call the decision-1 function, insert the result by write key (`ON CONFLICT DO NOTHING`), archive the message; a result that exists means the message was applied: archive only |
| Wait | poll the results table with backoff; `NOTIFY` only wakes the poll (Rule 5); the wait's bound is the caller's timeout; the result row is deleted by the purge |
| Reads | never queued |
| Setting | `ADAM_STORE_WRITE_PATH=direct|queue`; `queue` without pgmq installed exits 78 |
| Where | `crates/adam-store-postgres/src/queued.rs` behind `#[cfg(feature = "pgmq")]`; the same crate keeps one migration |

Mutations for Q1: consumer applies without writing the result (a stalled consumer then double-applies: the redelivery case
must fail); a second consumer on one queue (the order case must still pass, because the function takes the row lock and
compares the version, and the mutation that removes the compare must fail it).

Open: the pgmq documentation's FIFO or message-group read was listed but not described by the page fetched (*unverified*);
if it is mature, one queue with a group per run replaces N queues. Long polling and `pgmq.read` semantics under a
transaction-mode pooler (ADR 0092) are *unverified*.

## The survey: the other adapters

### `adam-store-sqlite` (`crates/adam-store-sqlite/src/lib.rs`)

One connection behind a `Mutex` (`:105`), every call on a blocking thread (`:207`–`:222`), WAL (`:151`). **No
`prepare_cached`** (0 uses; 3 `.prepare(`): statements are parsed on each call, which L2 removes (`Connection::prepare_cached`
or a statement set built at `open`). Operations at: `create_run` `:544`, `load_run` `:606`, `commit_run` `:642`,
`journal_put` `:866`, `claim_due` `:954`, `push_claim_due` `:1339`, `push_commit` `:1428`, `purge_finished` `:1496`, `gc_body`
`:1563`, `put_blob` `:1596`, `purge_blobs` `:1651`, `migrate` `:464`. 0082's S1 to S14 rows stand (not built). After this ADR:
S1 and S2 built; every statement prepared once; the body write's control flow (S10) stays Rust, since SQLite has no
procedures, and the Rust there is the measured exception.

### `adam-store-mongodb` (`crates/adam-store-mongodb/src/lib.rs`)

**No transactions, by design:** `:30`–`:34`, `README.md:14`, `:73`, `:124`, `compose.yaml:47`; MongoDB 5.0 or later, standalone
or replica set (`:140`). Operations: `create_run` `:900`, `load_*` `:969`–`:1010`, `commit_run` `:1024` (context read, rows,
`find_one_and_update` at `:1183`, compensation), `journal_put` `:1274` (insert, then a run check; the comment at `:1306` notes
the two are not atomic), `claim_due` `:1344` (find, `update_many`, find again, up to 3 tries at `:1388`; **three round trips
per try**, G1 makes it one `findOneAndUpdate` per run or one `updateMany` plus one find), `push_*` `:1549`–`:1725`
(`find_one_and_update` at `:1574`, `:1664`, `:1700`), `purge_finished` `:1725`, `put_blob` `:1832`, `sweep_blobs` `:2093`,
`gc_body` `:2070`. G1 per operation: one server call where the document model allows (pipeline updates need 4.2 or later;
the code's floor is 5.0, so allowed: *unverified* against the MongoDB manual); the commit with a body stays multi-step.

### `adam-memory-redis` (`crates/adam-memory-redis/src/lib.rs`)

`WATCH`/`MULTI`/`EXEC`, one connection per call (`:32`–`:38`, `:140`), a bounded retry (`:67`), `record` `:194`, `retire` `:243`,
`recall` `:232`. D1: one Lua script per write (`record`, `retire`), `recall` one `HGET`/`HVALS`; no connection per call; no retry
loop. Complication: the keyspace is one hash per audience (`key()` at `:135`), which is what makes one script atomic.

### Memory adapters (the same rule)

| Adapter | Where | Today | After |
|---|---|---|---|
| `PgMemory` | `crates/adam-store-postgres/src/memory.rs:242` (`record_stored`), `:313`, `:328` | a transaction of three statements: lock the scope and audience, count, upsert | fn-plpgsql `memory_record`, fn-sql `memory_recall`, `memory_retire` (M1); the limit inside |
| `MongoMemory` | `crates/adam-store-mongodb/src/memory.rs:128`–`:210` | **load all, decide in Rust, then `replace_one` or `insert_one`: not atomic** | see complications |
| `RedisMemory` | above | WATCH loop | script |
| Evidence adapters | not built (ADR 0093 S2 has `InProcessEvidence` only) | — | the same shape: `submit` upserts by `(promotion id, scope label)`, `gather` is a read |

### `adam-notify-postgres`

`send` is one `SELECT pg_notify(..) FROM unnest(..)` per batch (`crates/adam-notify-postgres/src/lib.rs:524`–`:559`): already
one statement; it stays. It is not a store write path: the pgmq wait uses `NOTIFY` only as a hint.

## What complicates the plan

1. **MongoDB has no transactions by design**, and the memory adapter is not atomic (`crates/adam-store-mongodb/src/memory.rs:128`
   to `:170`): two writers can both pass the audience limit and both insert. M1 for Mongo needs a document per audience
   (the lessons embedded, one `findOneAndUpdate` with a pipeline holding the limit) or a transaction. The embedded form
   changes the collection layout and needs a migration and a size bound (a document is limited to 16 MiB: *unverified*).
   The owner decides which; this ADR plans the first.
2. **The schema version is 11 and the memory table exists in every migration** (`:1041`): the memory functions must be created
   in every migration too, whatever the `memory` feature says, for the reason 0082's page and ADR 0081 give.
3. **Journal signature** (version 11) changes `journal_put`'s columns (P4 must carry them) and must stay the runtime's
   (ADR 0068); the function stores what it is given.
4. **`commit_run` has no key** (K1): a trait-adjacent break, flagged in the decision; the alternative (no key, the retry reads
   the record and compares) fails when two commits write the same state.
5. **SQLite statements are not cached** (`prepare_cached` 0 uses): L2 is a real speed-up, small in code.
6. **A procedure that commits** is unproven through the driver (0082's evidence); the sweep loop stays in Rust until a test
   proves it. This is the one place an adapter keeps a loop.
7. **Reads as functions and migration churn:** every read of `served` makes the function depend on the column; any later
   `ALTER` on the runs table drops and re-creates the list. The list is in one place (`migrate_functions`, `:1034`).
8. **Redis as scripts needs all keys passed in `KEYS`** to stay valid on a cluster (*unverified*).

## Evidence

| Claim | Status | Source |
|---|---|---|
| A `VOLATILE` function takes a fresh snapshot at the start of each query it runs; a `STABLE` or `IMMUTABLE` one uses the calling query's snapshot and sees a fixed view | *verified 2026-11-29* | https://www.postgresql.org/docs/18/xfunc-volatility.html |
| A `VOLATILE` function sees changes made by the command that calls it; a `STABLE` or `IMMUTABLE` one does not | *verified 2026-11-29* | https://www.postgresql.org/docs/18/xfunc-volatility.html |
| `pg_stat_statements.track = all` also tracks nested statements (inside functions); `toplevel` tells them apart; default `top`; set by a superuser | *verified 2026-11-29* | https://www.postgresql.org/docs/18/pgstatstatements.html |
| `SET FROM CURRENT` saves the value current at `CREATE FUNCTION`; `SECURITY INVOKER` is the default; an `sql_body` is parsed at definition | *verified 2026-11-29* | https://www.postgresql.org/docs/18/sql-createfunction.html |
| `FOR UPDATE` conflicts with all four row-lock modes; `FOR NO KEY UPDATE` conflicts with `FOR SHARE`, `FOR NO KEY UPDATE`, `FOR UPDATE` and does not block `FOR KEY SHARE`; in `READ COMMITTED` a `SELECT FOR UPDATE` that waited locks the updated row (or none if deleted) | *verified 2026-11-29* | https://www.postgresql.org/docs/18/explicit-locking.html |
| The page on SQL functions does not describe inlining; whether a `LANGUAGE sql` function (and a `BEGIN ATOMIC` body) is inlined into the caller | *unverified* | https://www.postgresql.org/docs/18/xfunc-sql.html (checked, silent) |
| A foreign-key check takes `FOR KEY SHARE` on the referenced row | *unverified* (known from the documentation of the lock modes; not read on this date) | — |
| Plan caching inside PL/pgSQL functions, and the generic-plan switch | *unverified* | — |
| pgmq runs "on any existing Postgres instance or installed as a Postgres Extension"; the plain-SQL route loads `pgmq-extension/sql/pgmq.sql` with `psql`; the README does not mention a shared library | *verified 2026-11-29* | https://github.com/pgmq/pgmq |
| pgmq: `pgmq.send(queue, msg, delay)`, `send_batch`, `read(queue, vt, qty)` (the visibility timeout is set at read), `pop`, `archive`, `delete`; "exactly once delivery of a message within a visibility timeout" | *verified 2026-11-29* | https://github.com/pgmq/pgmq |
| pgmq lists FIFO queues with message group keys; their read function and limits | *unverified* (named, not described, on the page fetched) | https://github.com/pgmq/pgmq |
| The extension route of pgmq needs no shared library; managed PostgreSQL and CloudNativePG images carry pgmq | *unverified* | — |
| MongoDB has no stored procedures in PostgreSQL's sense; server-side JavaScript (`$function`, `system.js`) exists and is not used; update pipelines need 4.2 or later; a document is at most 16 MiB | *unverified* | — |
| Redis `EVALSHA` scripts are atomic; `FUNCTION` needs Redis 7; Valkey runs scripts | *unverified* | — |
| A procedure that `COMMIT`s only from a top-level `CALL`; through the extended protocol of `tokio-postgres` | *verified 2026-11-27* (the first), *unverified* (the second) | 0082's page |

## Slice proofs (the new ones)

| Slice | Decisive cases | Broken on purpose |
|---|---|---|
| R1 | the existing read cases (`body_*`, listing, `activity`, `open_run_for_conversation`); a new `one_statement_per_operation` counting test; `every_function_is_created_and_answers` | a read function that ignores `served`; a count of 2 |
| K1 | new `commit_retry_after_a_lost_acknowledgement_lands_once`, `commit_different_write_same_version_conflicts`; `concurrent_commits_single_winner` | the key compare removed; the key compared but not stored |
| L1 | `claim_is_exclusive_under_concurrency`, `concurrent_commits_single_winner`, `conversation_race_single_winner`, a `pg_locks` case per function | the lock removed from `commit_run`; `SKIP LOCKED` removed from a claim |
| M1 | `memory_conformance!`, a new 16-writers-one-audience case for each adapter | the limit check after the write; (Mongo) the load and replace form must fail the new case before it is replaced |
| Q1 | `store_conformance!` with `queue`, the concurrency suite, a stalled-consumer redelivery case | the result row not written; two consumers without the version compare |
| L2 | the SQLite suite; a counting of prepares | — |
| G1 | the Mongo suite; the `counted()` test per operation | — |
| D1 | `memory_conformance!` on Redis; 16 writers | the script returning before the limit check |
| B1 | the recorded table | — |

## The stronger tests (not this ADR)

ADR 0095, written after this pull request merges, decides: property tests against the in-memory reference
(`adam-store-testkit`), the concurrency suite, fault injection (a killed connection, a stalled consumer, a lost
acknowledgement), performance budgets from B1's numbers, and the branches they run on (`main` and `fix/tests/*`). It checks the
invariants of decision 2 of the people page.
