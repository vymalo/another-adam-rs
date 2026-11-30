# 0094: the evidence, the survey and the gates

For people: [0094. The adapters are thin](../../../docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md),
which states the decisions. This page holds the survey (every operation of every adapter, with its `path:line`), the
facts with their sources, the gates, and what complicates the plan. It extends [0082's page](0082-the-sql-adapters-keep-their-rules-in-the-database.md)
and amends its decision 1.

Surveyed at `origin/main` `9ad5b053` on 2026-11-29. Line numbers are at that commit; re-read them before a slice.

**2026-11-29, phase F** (the final B1 on PostgreSQL 18.7, release builds, the slice table closed: [section](#phase-f-the-final-b1-before-adr-0094-and-after-phase-e-2026-11-29)). **2026-11-29, phase E built** (MongoDB memory in one document, Q1 the pgmq path for the commit and the journal append: [section](#phase-e-mongodb-memory-in-one-document-and-the-pgmq-path-2026-11-29)). **2026-11-29, phase D built** (G1 MongoDB, D1 Redis, M1 for MongoDB, the SQLite claim fix: [section](#phase-d-mongodb-and-redis-built-2026-11-29)). **2026-11-29, phase C built** (SQLite: S1, S2, L2, [section](#phase-c-sqlite-built-2026-11-29-schema-version-4)). **2026-11-29, phase B built** (P6, P7, R1, L1, M1, [section below](#phase-b-built-2026-11-29-schema-version-13)): every PostgreSQL store operation and `PgMemory`'s three calls are one function call. The survey tables below describe the code before phase A.

**2026-11-29, phase A built** (P3, P4, P5, K1 and the B1 harness, [measurements](#b1-measurements)): the rows of the survey
below that name `commit_run`, `journal_put`, `commit_parts`, `write_body` and `plan_body` describe the code **before**
phase A; the functions are `sched_at_function`, `journal_put_function` and `commit_run_function` in the same file.

## State at the survey: what 0082 has built

0082's people page says P0, P1, P2 are built and P3 to P7, S1, S2 are not. The code agrees:

| Slice | Status at `9ad5b053` | Evidence |
|---|---|---|
| P0, P1, P2 | built | `crates/adam-store-postgres/src/lib.rs:1034` (`claim_due_function` is the only function), the `served` column, floor 18 |
| P3 `sched_at` + headless commit | **built** (phase A, 2026-11-29, schema 12) | `sched_at_function`, `commit_run_function` in `crates/adam-store-postgres/src/lib.rs`; the create statement calls `sched_at` |
| P4 journal append | **built** (phase A, schema 12) | `journal_put_function`; carries `signature` |
| P5 commit with head, body, refs | **built** (phase A, schema 12) | the same `commit_run` function; `commit_parts`, `write_body`, `plan_body`, `finish_commit`, `commit_conflict` are gone; the collection of superseded generations runs inside it (best effort, an `EXCEPTION WHEN OTHERS` block). The `gc_body` trait method stays an inline statement until P7 |
| P6 push claim and commit | **built** (phase B, schema 13) | `push_claim_due`, `push_commit` in `crates/adam-store-postgres/src/functions.rs` |
| P7 purge, sweep, body collection | **built** (phase B, schema 13) | `purge_finished`, `purge_blobs`, `gc_body` in `functions.rs`; the batch loop stays in `lib.rs` |
| S1, S2 SQLite | **built** (phase C, schema 4) | `Sql::rule_statements` in `crates/adam-store-sqlite/src/lib.rs`; the survey's SQLite lines are those of `9ad5b053` |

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

## B1 measurements

The harness is `crates/adam-store-postgres/tests/baseline.rs` (`#[ignore]`d; `cargo test -p adam-store-postgres --test
baseline -- --ignored --nocapture`, README of the crate). It uses only the public `Store` API, so the same file runs
before and after a change. **Statements** are what the server executes per call, from `pg_stat_statements` (reset before
one counted call per operation, then the sum of `calls`; `track = top`, so a statement inside a function is not counted
and a function call is one). Latency is wall time per call over a fixed count after ten warm-up calls.

How it was measured, 2026-11-29:

* **Before:** the store code of `9ad5b053` (the ADR branch `01f5b261` adds only the ADR; the harness commit `cf1091a2` adds
  only the test file), 200 timed calls per operation.
* **After phase A:** the working tree of the commit that follows `cf1091a2` (`05fafac1`, schema version 12), 500 timed calls
  per operation.
* **Server: PostgreSQL 16.15, not 18.7.** This sandbox has no PostgreSQL 18 and no Docker; adding PGDG's apt repository, installing a build tool and a source
  build were not permitted to the agent that ran this, so the suite ran on the distribution's 16.15 with a local, never
  committed shim: `served` as `STORED` instead of `VIRTUAL` (a virtual generated column is 18 only) and the floor at 16.
  Everything else (`BEGIN ATOMIC`, `FOR NO KEY UPDATE`, `jsonb`) is 14 or earlier. **The numbers are therefore indicative
  only; the owner re-runs the harness against the compose PostgreSQL 18.7 to replace them.** The statement counts do not
  depend on the server version.
* **Machine:** a 4 vCPU Firecracker VM (Linux 6.18), the server on loopback TCP, `fsync = off`, `synchronous_commit = off`,
  `shared_preload_libraries = pg_stat_statements`, a pool of 4 connections, one client task. **Latency noise between two
  runs of the same code is up to 2x** (an operation this change does not touch moved from 1.1 ms to 3.1 ms p50 between
  two runs), so read a latency only where the statements changed.

| operation | stmts before | p50 before (µs) | p99 before (µs) | stmts after A | p50 after A (µs) | p99 after A (µs) | stmts after B | p50 after B (µs) | p99 after B (µs) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| create_run | 1 | 373 | 4782 | 1 | 500 | 955 | 1 | 603 | 995 |
| load_run | 1 | 212 | 2850 | 1 | 191 | 358 | 1 | 197 | 432 |
| load_head | 1 | 317 | 4627 | 1 | 176 | 630 | 1 | 181 | 645 |
| run_header | 1 | 217 | 1981 | 1 | 209 | 443 | 1 | 191 | 545 |
| open_run_for_conversation | 1 | 89 | 370 | 1 | 223 | 629 | 1 | 205 | 516 |
| lease_until | 1 | 88 | 257 | 1 | 184 | 379 | 1 | 256 | 1143 |
| commit_run: headless | 1 | 306 | 643 | 1 | 389 | 773 | 1 | 579 | 1431 |
| commit_run: parked with a wake time | 1 | 391 | 700 | 1 | 481 | 982 | 1 | 629 | 1311 |
| commit_run: conflict (stale version) | 2 | 480 | 5290 | 1 | 301 | 628 | 1 | 270 | 428 |
| commit_run: missing run | 2 | 566 | 4809 | 1 | 239 | 523 | 1 | 241 | 1079 |
| commit_run: with a head | 4 | 998 | 4567 | 1 | 419 | 723 | 1 | 679 | 1202 |
| commit_run: head and first body (8 rows) | 7 | 1919 | 9273 | 1 | 1041 | 2445 | 1 | 957 | 1487 |
| commit_run: head and body append (1 row) | 7 | 2184 | 8621 | 1 | 2356 | 4468 | 1 | 1174 | 2127 |
| commit_run: two blob references | 5 | 866 | 1312 | 1 | 559 | 1010 | 1 | 750 | 1403 |
| journal_put: a new entry | 1 | 367 | 630 | 1 | 241 | 660 | 1 | 447 | 1216 |
| journal_put: a replay (same name) | 2 | 213 | 607 | 1 | 257 | 490 | 1 | 420 | 2169 |
| journal_put: another name (non-determinism) | 2 | 206 | 2437 | 0 | 316 | 865 | 0 | 321 | 710 |
| journal_get | 1 | 78 | 320 | 1 | 202 | 504 | 1 | 136 | 597 |
| journal_list (all entries of the run) | 1 | 1141 | 1634 | 1 | 2587 | 3379 | 1 | 3626 | 8171 |
| claim_due (limit 1) | 1 | 801 | 1732 | 1 | 1125 | 2645 | 1 | 1396 | 4163 |
| claim_due (pinned, limit 1) | 1 | 753 | 4586 | 1 | 1103 | 3249 | 1 | 1047 | 1561 |
| renew_lease | 1 | 185 | 383 | 1 | 219 | 744 | 1 | 708 | 2947 |
| release_lease | 1 | 63 | 171 | 1 | 157 | 313 | 1 | 227 | 442 |
| activity | 1 | 574 | 760 | 1 | 1448 | 2303 | 1 | 1281 | 4230 |
| list_runs (prefix, page of 20) | 1 | 630 | 1818 | 1 | 449 | 1122 | 1 | 574 | 3816 |
| count_runs (prefix) | 1 | 88 | 198 | 1 | 233 | 584 | 1 | 604 | 4412 |
| push_put (replace) | 1 | 250 | 4257 | 1 | 537 | 1024 | 1 | 433 | 917 |
| push_list | 1 | 113 | 467 | 1 | 180 | 354 | 1 | 90 | 656 |
| push_claim_due (limit 1) | 1 | 604 | 3442 | 1 | 442 | 880 | 1 | 920 | 3975 |
| push_commit | 1 | 373 | 3477 | 1 | 304 | 928 | 1 | 365 | 650 |
| push_delete | 1 | 243 | 502 | 1 | 210 | 582 | 1 | 244 | 423 |
| put_blob (4 KiB, new) | 1 | 464 | 3635 | 1 | 232 | 403 | 1 | 316 | 3140 |
| blob_stored | 1 | 200 | 408 | 1 | 143 | 194 | 1 | 264 | 2521 |
| get_blob (4 KiB) | 1 | 280 | 2189 | 1 | 156 | 244 | 1 | 268 | 2735 |
| body_list (50 rows) | 1 | 552 | 5083 | 1 | 317 | 579 | 1 | 264 | 1029 |
| gc_body (nothing to collect) | 1 | 173 | 352 | 1 | 375 | 675 | 1 | 671 | 4309 |
| purge_finished (5 finished runs per call) | 2 | 872 | 5749 | 2 | 531 | 1091 | 1 | 523 | 2462 |
| purge_blobs (nothing old enough) | 1 | 166 | 1301 | 1 | 164 | 336 | 1 | 342 | 1052 |
| memory record (a new lesson) | – | – | – | – | – | – | 1 | 540 | 2836 |
| memory recall (one lesson) | – | – | – | – | – | – | 1 | 259 | 2036 |
| memory retire (already retired) | – | – | – | – | – | – | 1 | 436 | 3013 |

What changed, by statements: `commit_run` with a head 4 to 1, with a head and a body 7 to 1, with blob references 5 to 1,
a stale or missing run 2 to 1; `journal_put` of a replay 2 to 1. The non-determinism case reads **0** after: the
statement raised, and `pg_stat_statements` does not record a statement that failed (it read 2 before because the winner's
read was a second, successful statement), so 0 means one failed statement, not none. `purge_finished` stays 2 (the batch
loop and the blob sweep are P7). Every other operation was already one statement and stays one; R1 (reads and the rest as
functions) does not change a count, only the form.

Latency where the count fell: a commit with a head and a first body 1.9 ms to 1.0 ms p50, a body append 2.2 to about
2.3 ms (the append is dominated by sending the full transcript each time, 9 to 500 rows in this run, which the old code
also did), blob references 0.87 to 0.56 ms, a head 1.0 to 0.42 ms; a headless commit 0.31 to 0.39 ms (the function does a
row lock and a second statement where the old code did one `UPDATE`; within the noise). Nothing got slower beyond the
noise except possibly that headless commit.

Statements counted are client round trips: the client sends each prepared statement as one pipelined message
(`Bind`, `Execute`, `Sync`), and a transaction's `BEGIN` and `COMMIT` are two more round trips. The first use of a
statement on a connection also needs a `Parse` round trip, which `pg_stat_statements` does not count and the harness
warms away.

## Phase B: built 2026-11-29, schema version 13

PostgreSQL only; the same sandbox (PostgreSQL 16.15, the local shim of phase A: `served` stored, the floor lowered to 16,
never committed). The SQL of the new functions is `crates/adam-store-postgres/src/functions.rs`, the four of phase A and
phase A's `commit_run` stay in `lib.rs`; the memory functions are created by `memory_lesson_ddl`, so `PgStore::migrate` and
`PgMemory::migrate` both create them.

| Slice | What is built | Where |
|---|---|---|
| fix from phase A | `commit_run` takes `in_body_from` and the rows from there; the store sends only the rows after the run's known length | `commit_run_function`, `BodyHints` in `lib.rs`; `a_stale_body_hint_is_corrected_by_the_function` |
| R1 | the reads (`load_run`, `load_head`, `run_header`, `open_run`, `journal_get`, `journal_list`, `lease_until`, `activity`, `list_runs_prefix`/`_exact`, `count_runs_prefix`/`_exact`, `body_list`, `push_list`, `blob_stored`, `get_blob`; `STABLE`), `create_run`, `renew_lease`, `release_lease`, `push_put`, `push_delete`, `put_blob` (`VOLATILE`, `LANGUAGE sql`) | `functions.rs`; `every_function_is_created_and_answers` lists every function with a call |
| P6 | `push_claim_due` (sql, `FOR NO KEY UPDATE SKIP LOCKED`), `push_commit` (PL/pgSQL, outcomes `missing`, `conflict`, `ok`) | `functions.rs` |
| P7 | `purge_finished` (PL/pgSQL: a batch of finished runs, then a batch of blobs the deletes freed; both counts), `purge_blobs`, `gc_body`; the loop is in Rust | `functions.rs`, `lib.rs` |
| L1 | the lock review below; `claim_due` now takes `FOR NO KEY UPDATE SKIP LOCKED` (was `FOR UPDATE`), `journal_put` takes `FOR KEY SHARE` on the run first, `commit_run` raises `AD003` if its guarded update finds no row (so a lock removed on purpose rolls the body rows back instead of answering `ok` with a null row) | `tests/concurrency.rs` |
| M1 | `memory_record` (limit inside), `memory_recall`, `memory_retire` | `functions.rs`, `memory.rs`; `sixteen_writers_on_one_audience_stay_within_its_limit` |
| B1 | the harness covers every operation and the memory's three; `ADAM_B1_ASSERT=1` fails the run when an operation takes more than one statement | `tests/baseline.rs` |

### Where phase B differs from the design above

* **`commit_run` and the "send only the new rows" fix.** The function cannot know the head's length before the call, and a
  second statement to read it would make a commit 2. So the store keeps a bounded map (4096 runs, emptied when full) of the
  body length it last wrote or read (`load_run`/`load_head` learn `body.len` from a head), sends the rows from that length
  (`in_body_from`), and the function computes the real start under the run's lock: a hint at or below the real start costs
  bytes only (rows below the start are ignored); a hint above it is the outcome `need_rows` with the real start in `actual`,
  nothing written, and the store sends again once from there (two statements, only after a stale hint). A cold store (a
  restart, or a run another worker stepped last) sends the whole transcript once. A compaction (`generation: Some`) always
  sends all, as the new generation needs. The adopted-row semantics are unchanged (the rows sent are still compared with
  what is there). Statement count of a commit with a body stays 1 in the harness; the append moved from about 2.3 ms to
  about 1.2 ms p50 (noise up to 2x), the transcript of the harness being 9 to 500 rows.
* **`list_runs` and `count_runs` are four functions** (`_prefix` and `_exact`), not one with the scope as an argument: the
  prefix compares a range of the index plus `starts_with`, the exact scope one equality, and one body with an `OR` of the two
  would be planned as the worse. The prefix bound is an argument (`in_upper`), as the people page says.
* **Push functions lock the push row, not the run row.** A push configuration is its own aggregate `(run, id)`; locking the
  parent run for a delivery would serialise deliveries with the run's commits for nothing. `push_put` inserts, so the foreign
  key takes `KEY SHARE` on the run.
* **`journal_put` takes `FOR KEY SHARE` on the run row**, not `NO KEY UPDATE`: a run's parallel steps append concurrently
  (the primary key `(run, seq)` serialises two writers of one step), and `KEY SHARE` blocks neither them nor a commit.
* **The lease calls and the claim are single statements**; their lock is the statement's own, tested by mode below.
* **One statement per operation is a harness gate, not a CI test**: it needs `pg_stat_statements` preloaded, which the CI
  service container does not have. `ADAM_B1_ASSERT=1 cargo test -p adam-store-postgres --features memory --test baseline --
  --ignored` is the gate; run it against a server that has the module.
* **`purge_finished` counts two statements as one**: a batch of runs and a batch of blobs in one call; the Rust loop repeats it
  while either count reaches the batch size (500). Its blob count is not returned to the caller (the trait returns the runs).
* **The sweep loop stays in Rust** (0082 decision 6), *verified 2026-11-29 on PostgreSQL 16.15* by
  `a_committing_procedure_cannot_run_in_the_transaction_the_timeout_opens`: a procedure that `COMMIT`s runs as a top-level
  `CALL` through `tokio-postgres`' extended protocol when no transaction is open, and is refused with `2D000` inside one; the
  store opens one around every statement when `statement_timeout_ms` is set (`SET LOCAL`), and a transaction-mode pooler may
  hold one too. So the loop would work only for a deployment with neither, which is not a design.
* **Memory** has no `AD` code for a full audience: `memory_record` answers `outcome = 'full'` (a lost race is an outcome,
  decision 1), and the Rust side maps it to `AudienceFull`. `memory_retire` is PL/pgSQL, not the CTE of before: the update has
  to see what a concurrent record committed while this call waited for the audience's lock, which needs the snapshot taken after
  the wait.

### The lock review (L1)

| Function | Lock, in order | Case that holds it |
|---|---|---|
| `commit_run` | run row `FOR NO KEY UPDATE`, before the version compare and any write | `a_commit_locks_the_run_before_it_writes`, `concurrent_commits_single_winner`; the mode by `each_write_function_takes_the_weakest_lock_that_serialises_it` |
| `journal_put` | run row `FOR KEY SHARE` | the mode case (a commit's `NO KEY UPDATE` is not blocked, `FOR UPDATE` is) |
| `claim_due` | candidate rows `FOR NO KEY UPDATE SKIP LOCKED` | `a_claim_skips_a_run_another_claim_holds`, `two_claimers_never_both_own_a_lease`, `tests/claim.rs`; the mode case |
| `renew_lease`, `release_lease` | the `UPDATE`'s own row lock (`NO KEY UPDATE`: no key column changes), owner checked in the `WHERE` (renew also the expiry) | `a_lease_calls_check_the_owner`; the mode case |
| `push_commit` | the configuration `FOR NO KEY UPDATE`, before the version compare | `a_push_commit_locks_its_row_first`, `push_commits_and_claims_have_one_winner`; the mode case |
| `push_claim_due` | the configurations `FOR NO KEY UPDATE SKIP LOCKED` | `tests/claim.rs`, `push_commits_and_claims_have_one_winner`; the mode case |
| `purge_finished` | the runs `FOR UPDATE SKIP LOCKED` (a delete needs it), then the blobs | `a_purge_skips_a_run_another_transaction_holds` |
| `gc_body` | run row `FOR NO KEY UPDATE` first, **when there is something to delete** (a call that finds nothing writes nothing, so it takes no lock: phase G) | `gc_body_waits_for_the_run_row_lock`, `gc_body_with_nothing_to_delete_does_not_take_the_run_row_lock` |
| `memory_record`, `memory_retire` | advisory lock on `(scope, audience)` first (the rows may not exist yet), a fresh snapshot after it | `sixteen_writers_on_one_audience_stay_within_its_limit` |
| `create_run`, `push_put`, `put_blob` | none of their own: the unique indexes and the primary keys serialise them | the conformance cases (`create_duplicate_id`, `conversation_race_single_winner`) |

The mode cases probe from a second connection with `SELECT .. FOR <mode> NOWAIT` while the function's transaction is open:
`FOR KEY SHARE` must succeed (so a foreign-key check, a journal insert, is not blocked) and `FOR NO KEY UPDATE` must fail
with `55P03`. The pairs `a_*_locks_*_first` hold a transaction that has bumped a version and start a second commit, which
must wait (not finish in 400 ms) and then lose cleanly: with the lock taken after the writes it would read the old
version, write its rows, and find no row to update.

### Mutations run on the phase B functions (fresh prefix, PostgreSQL 16.15 with the shim)

Each line applied to the function text, the cases run, the failing ones listed (the script is a throwaway of the session;
the mutation is the text in the first column):

| Mutation | Failing cases |
|---|---|
| `commit_run`: the run lock removed | `a_commit_locks_the_run_before_it_writes`, `concurrent_commits_single_winner` |
| `commit_run`: `FOR UPDATE` for `FOR NO KEY UPDATE` | `each_write_function_takes_the_weakest_lock_that_serialises_it` |
| `commit_run`: the `need_rows` check removed | `a_stale_body_hint_is_corrected_by_the_function` |
| `claim_due`: `SKIP LOCKED` removed | `a_claim_skips_a_run_another_claim_holds`, `a_run_claim_skips_a_row_another_transaction_holds` |
| `claim_due`: the row lock removed | the same two, and `two_claimers_never_both_own_a_lease` |
| `claim_due`: `FOR UPDATE` for `FOR NO KEY UPDATE` | the mode case |
| `journal_put`: `FOR UPDATE` for `FOR KEY SHARE` | the mode case |
| `push_commit`: the row lock removed | `a_push_commit_locks_its_row_first`, `push_commits_and_claims_have_one_winner` |
| `push_claim_due`: `SKIP LOCKED` removed | `a_push_claim_skips_a_row_another_transaction_holds` |
| `push_claim_due`: the row lock removed | that case and `push_commits_and_claims_have_one_winner` |
| `renew_lease`: the owner check removed | `a_lease_calls_check_the_owner` |
| `renew_lease`: the expiry check removed | `a_lease_calls_check_the_owner` |
| `release_lease`: the owner check removed | `a_lease_calls_check_the_owner` |
| `gc_body`: the run lock removed | `gc_body_waits_for_the_run_row_lock` |
| `purge_finished`: `SKIP LOCKED` removed | `a_purge_skips_a_run_another_transaction_holds` |
| `memory_record`: the advisory lock removed | `sixteen_writers_on_one_audience_stay_within_its_limit` |
| `memory_record`: the limit not checked | `a_full_audience_refuses_another_lesson`, `a_full_audience_refuses_a_revived_lesson` |

### Run in phase B

`cargo test -p adam-store-postgres --features memory --no-fail-fast` with `ADAM_TEST_REQUIRE_DB=1` on PostgreSQL 16.15 with the
shim: everything passes except the same three that fail only under the shim (`the_floor_is_postgresql_18`, the fixture
statement equality, `a_version_7_schema_gets_the_served_column_without_a_rewrite`); the first two pass on the unshimmed
source and the fixture `schema-v13.sql` was regenerated from it. The version 7 test and the floor against a real 18 were not
run (no PostgreSQL 18 here). MongoDB, SQLite, the other crates' database suites and `adam-notify-postgres` were not run
against the schema (not touched, not installed); CI's `conformance` job runs them.

### K1: what differs from the design above

The design said the function stores `last_write_key` **and** `last_result_version`. Only the key is stored: a replay
needs `version = expected + 1`, and at that version the run row **is** the recorded result (its status, wake time and
`updated_at` are what the keyed commit wrote), so a second column would hold the version the row already has. A later
commit replaces the key, so a replay is only ever the last commit's; a retry after another commit is a plain `Conflict`.
The conformance cases are `commit_retry_after_a_lost_acknowledgement_lands_once` and
`commit_different_write_same_version_conflicts`; `tests/commit_function.rs` adds the stored key, a retry carrying a body
and blobs, and sixteen concurrent copies of one commit. The runtime does not set a key yet (not in phase A). The
SQLite store is schema version 3 and MongoDB stores `last_write_key` on the run document.

### Mutations run on the phase A functions (fresh prefix, PostgreSQL 16.15 with the shim)

| Mutation | Failing cases |
|---|---|
| the key compare of `commit_run` replaced by `true` | `commit_different_write_same_version_conflicts` (1 of 83) |
| the key not stored by the update | `the_key_is_stored_with_the_commit_and_replaced_by_the_next`, `a_retried_commit_with_a_body_and_blobs_writes_nothing_again`, `concurrent_retries_of_one_commit_land_once` |
| `journal_put` not comparing the name | `journal_detects_nondeterminism` |
| `sched_at` giving a parked run its update time | `the_sched_at_function_is_the_cores_rule` |
| a live different body row adopted (`v_live > 0` replaced by `false`) | `a_live_foreign_row_with_a_different_message_is_a_conflict` |

### What was not run in phase A

The PostgreSQL 18 floor test, the version-12 fixture comparison and `a_version_7_schema_gets_the_served_column_without_a_rewrite`
fail on the sandbox's 16 **because of the shim** (they assert the floor, the `VIRTUAL` text and `attgenerated = 'v'`); the
fixture was regenerated from the unshimmed source. MongoDB was not run (not installed; its tests skip without
`ADAM_TEST_MONGODB_URI`); its K1 code compiles and is exercised by CI's conformance job. `ADAM_TEST_REQUIRE_DB=1` was set for the PostgreSQL runs.

## Phase C: SQLite built (2026-11-29), schema version 4

S1, S2 and L2 in `crates/adam-store-sqlite` (`SCHEMA_VERSION` 4; versions 1, 2 and 3 upgrade in place by `migrate`, which creates the
view and the triggers whole when the stamp is below 4). `Sql::new` builds every statement's text once; `query_optional`,
`query_all` and `execute` prepare through `prepare_cached` (capacity 512, set at `open`); the one `prepare` left is the
migration's `PRAGMA table_info`. `rusqlite` gains the `cache` (it is what `prepare_cached` is) and `trace` features in the
workspace manifest (`hashlink` joins `Cargo.lock`; the probe's lockfile already had it).

### The rules and where they are

| Rule | Object | Refusal |
|---|---|---|
| served document | view `{p}runs_served`; the claim repeats the `CASE` in its `RETURNING` (`SERVED_STATE`) | |
| `sched_at` | triggers `{p}runs_sched_insert`, `{p}runs_sched_update` (`AFTER UPDATE OF status, wake_at, updated_at`) | |
| version steps by one | `{p}runs_version_step` (new, from decision 2 of the people page) | `adam:version_step` (`InvalidInput` through `classify`) |
| journal determinism | `{p}journal_determinism` and `INSERT .. ON CONFLICT (run_id, seq) DO UPDATE SET name = name RETURNING` | `adam:nondeterminism` (the winner is read for the error) |
| body slot | `{p}body_slot` (`BEFORE INSERT`: a different message from another writer, written less than 5 minutes before) and `INSERT .. SELECT .. json_each .. ON CONFLICT DO UPDATE .. WHERE writer <> and message <>` | `adam:body_conflict` (`Conflict`, `actual = expected`) |
| collect superseded generations | `{p}runs_gc_body` (`AFTER UPDATE OF head_version`, when the head moved): other generations written an hour before `NEW.updated_at` | |
| blob digest | `{p}blob_digest` (hex), `CHECK (length(digest) = 64)` | `adam:blob_digest` |
| claim | `UPDATE .. WHERE id IN (SELECT .. ORDER BY sched_at, id LIMIT ?) RETURNING`; agents and busy runs are JSON arrays read with `json_each`; Rust sorts the result | |
| purge | one `DELETE` of the runs, then the blob sweep, in one transaction | |

### Where it differs from the design above

* **S3 (the create's pre-read) goes, with a second statement on the refusal path.** SQLite reports the conversation's
  unique index before the primary key, so a duplicate id in a busy conversation read as `ConversationBusy`; the unique
  violation now reads `SELECT 1 .. WHERE id = ?` and answers `AlreadyExists` first (`a_create_names_which_constraint_refused_it`).
* **S10 is smaller than the survey said.** Resolving a body slot (adopt, take over from a dead attempt, refuse a live one)
  is one `INSERT .. ON CONFLICT` and a trigger, not control flow in Rust. What stays Rust is the **plan**: the generation, the
  first row to write, the head's patch (`head_body`, `set_head_body` of `adam-core`) and the input checks (`body row i has
  index j`, the append past the rows given). It reads the head with one statement (`commit_context`), so a commit with a body
  is five statements (`BEGIN`, context, rows, update, `COMMIT`) and one more with blob references' own insert.
* **A lost commit, another name in the journal and a duplicate create cost a second statement**, to say who won: `RAISE`
  takes a literal, so the actual version and the recorded name cannot ride in the refusal. PostgreSQL's functions return them.
* **Body messages are compared as text** (the serde text the store wrote), not as JSON values; the serializer sorts keys, so
  a message the store wrote compares equal to itself. A row another tool wrote with another key order is a conflict.
* **A purge is two statements** (`DELETE` of the runs, the blob sweep) in one transaction, because the sweep's cutoff is an
  argument a trigger cannot see. The foreign keys' cascade actions are counted by SQLite's trace as statements, which is why
  the harness reads 24 for five runs both before and after.
* **The superseded generation is collected inside the commit's statement** (a trigger), not after its transaction and
  ignoring errors as before: it is one indexed `DELETE`.
* **Latency of `claim_due` and `list_runs` read as higher in this workload** (a debug build, p50, a loaded VM); investigated
  in phase D, [below](#phase-d-sqlite-the-claim-regression-2026-11-29).

### Tests

`tests/rules.rs`: `sched_at_follows_status_wake_time_and_update_time`, `a_version_moves_by_one_and_only_one`,
`a_journal_position_holds_one_name`, `a_journal_entry_of_no_run_is_not_found`, `a_blob_digest_is_lower_case_hex`,
`a_body_slot_is_taken_over_only_from_a_dead_attempt`, `a_superseded_generation_is_collected_by_the_commit_that_supersedes_it`,
`the_served_view_answers_the_head_only_when_it_is_current`, `a_create_names_which_constraint_refused_it`,
`a_push_configuration_of_no_run_is_not_found`, `files_of_every_earlier_version_get_the_rules` (3, 2 and 1: the earlier schema
is the current one with the objects and columns dropped, rows kept), `statements_per_operation_stay_within_the_budget`,
`every_statement_is_prepared_through_the_cache`. The rules are proven on the file with raw SQL, so another writer meets
them. `tests/baseline.rs` is the B1 harness (below).

### Mutations run (each edit made alone in `src/lib.rs`, then `cargo test -p adam-store-sqlite --no-fail-fast`)

| Mutation | Failing cases |
|---|---|
| `sched_at` of a runnable run ignores `wake_at` | `claim_respects_due_rules`, `sched_at_follows_status_wake_time_and_update_time` |
| the version-step trigger's condition replaced by `false` | `a_version_moves_by_one_and_only_one` |
| collection of the head's own generation (`<>` replaced by `=`) | `a_superseded_generation_is_collected_by_the_commit_that_supersedes_it` |
| collection never deletes (`AND false`) | the same case |
| the journal trigger does not compare names | `a_journal_position_holds_one_name`, `journal_detects_nondeterminism` |
| the body-slot trigger never refuses | `a_body_slot_is_taken_over_only_from_a_dead_attempt` |
| the digest trigger accepts upper-case hex | `a_blob_digest_is_lower_case_hex` |
| the view always serves the head | `body_a_stale_head_serves_the_state`, `the_served_view_answers_the_head_only_when_it_is_current` |
| the create does not look for the id | `a_create_names_which_constraint_refused_it` |
| the claim ignores the pinned owner | five of the pinned and worker-lease cases (`pinned_claim_never_gives_a_run_to_another_worker`, ...) |
| the claim does not exclude busy runs | `claim_skips_busy_runs` |

### B1 for SQLite

`crates/adam-store-sqlite/tests/baseline.rs` (`#[ignore]`d; `cargo test -p adam-store-sqlite --test baseline -- --ignored
--nocapture`, `ADAM_B1_N`), the PostgreSQL harness's workload on one SQLite file in WAL mode. **Statements** are what SQLite
starts per call, from `trace_v2` (`SqliteStore::trace_statements`): `BEGIN` and `COMMIT` count, a trigger's statements do
not. Latency is wall time per call (a blocking thread, the one connection) over 300 calls after ten warm-up calls.
**Before** is `239d16df` (the harness and the trace hook on the unchanged store), **after** is the working tree of phase C.
Machine: the same 4 vCPU VM as the PostgreSQL table, a debug build (the two columns are comparable, not absolute); read
a latency only where the statements changed.

| operation | stmts before | p50 before (µs) | p99 before (µs) | stmts after | p50 after (µs) | p99 after (µs) |
|---|---:|---:|---:|---:|---:|---:|
| create_run | 5 | 322 | 6138 | 1 | 145 | 898 |
| load_run | 1 | 99 | 335 | 1 | 74 | 665 |
| load_head | 1 | 107 | 361 | 1 | 96 | 3541 |
| run_header | 1 | 87 | 312 | 1 | 57 | 1701 |
| open_run_for_conversation | 1 | 121 | 400 | 1 | 52 | 2856 |
| lease_until | 1 | 51 | 248 | 1 | 45 | 1684 |
| commit_run: headless | 5 | 191 | 4503 | 1 | 129 | 4216 |
| commit_run: parked with a wake time | 5 | 169 | 583 | 1 | 87 | 537 |
| commit_run: conflict (stale version) | 3 | 64 | 237 | 2 | 82 | 2234 |
| commit_run: missing run | 3 | 56 | 321 | 2 | 73 | 3299 |
| commit_run: with a head | 5 | 171 | 2687 | 1 | 119 | 1745 |
| commit_run: head and first body (8 rows) | 15 | 467 | 12560 | 5 | 436 | 9691 |
| commit_run: head and body append (1 row) | 8 | 664 | 6204 | 5 | 689 | 2848 |
| commit_run: two blob references | 7 | 280 | 8058 | 4 | 331 | 5076 |
| journal_put: a new entry | 3 | 95 | 574 | 1 | 92 | 4449 |
| journal_put: a replay (same name) | 4 | 86 | 323 | 1 | 88 | 2069 |
| journal_put: another name (non-determinism) | 4 | 100 | 2664 | 2 | 74 | 2062 |
| journal_get | 1 | 69 | 932 | 1 | 59 | 275 |
| journal_list (all entries of the run) | 1 | 1368 | 4963 | 1 | 1330 | 2115 |
| claim_due (limit 1) | 5 | 235 | 2489 | 1 | 685 | 1280 |
| claim_due (pinned, limit 1) | 5 | 199 | 679 | 1 | 687 | 1034 |
| renew_lease | 3 | 36 | 265 | 1 | 53 | 272 |
| release_lease | 3 | 29 | 199 | 1 | 50 | 229 |
| activity | 1 | 721 | 4602 | 1 | 942 | 1606 |
| list_runs (prefix, page of 20) | 1 | 336 | 2518 | 1 | 660 | 883 |
| count_runs (prefix) | 1 | 62 | 254 | 1 | 68 | 107 |
| push_put (replace) | 4 | 356 | 5568 | 1 | 160 | 337 |
| push_list | 1 | 90 | 435 | 1 | 109 | 149 |
| push_claim_due (limit 1) | 5 | 348 | 2579 | 1 | 429 | 522 |
| push_commit | 3 | 337 | 4791 | 1 | 123 | 396 |
| push_delete | 3 | 99 | 340 | 1 | 89 | 332 |
| put_blob (4 KiB, new) | 3 | 119 | 8057 | 1 | 107 | 650 |
| blob_stored | 1 | 49 | 209 | 1 | 66 | 211 |
| get_blob (4 KiB) | 1 | 51 | 1345 | 1 | 94 | 255 |
| body_list (50 rows) | 1 | 228 | 543 | 1 | 298 | 721 |
| gc_body (nothing to collect) | 3 | 109 | 296 | 1 | 79 | 266 |
| purge_finished (5 finished runs per call) | 24 | 297 | 4387 | 24 | 187 | 8619 |
| purge_blobs (nothing old enough) | 3 | 46 | 233 | 1 | 50 | 183 |

Statements fell where the code spent them: a create 5 to 1, a headless commit 5 to 1, a claim 5 to 1, the lease calls
3 to 1, a journal append 3 to 1 (a replay 4 to 1), a push claim 5 to 1, a push commit 3 to 1, a first body 15 to 5, a blob
put 3 to 1. Latency fell with them (create 322 to 123 µs p50, a headless commit 191 to 125, a body commit 467 to 422,
`gc_body` 109 to 66), with the exceptions in the section above (`claim_due`, `list_runs`, `activity`, `journal_list` within
noise or slower on the planner's choice). The p99 of a SQLite call is dominated by the WAL checkpoint and varies 2x between runs.

### Run in phase C

`cargo test -p adam-store-sqlite --no-fail-fast`: unit 1, conformance 84, process 2 (+1 child, ignored), rules 13, schema 4,
all pass; the baseline is `#[ignore]`d. SQLite is bundled, so nothing was skipped. The `tools/sqlite-probe` build and the
embedded-deps check are in the pull request's gates.

## Phase D: SQLite, the claim regression (2026-11-29)

The phase C table read `claim_due` 235 to 685 µs, `list_runs` 336 to 660, `activity` 721 to 942, `renew_lease` 36 to 53 and
`release_lease` 29 to 50 (p50). Investigation:

* **The plan.** `EXPLAIN QUERY PLAN` of the claim's inner select: with `agent IN (SELECT value FROM json_each(?))` SQLite
  searches `{p}runs_due` by `agent=? AND sched_at<?` and then adds `USE TEMP B-TREE FOR ORDER BY` (it cannot see one agent);
  `agent = ?` walks the index in order, no sort. `id NOT IN (SELECT value FROM json_each(?))` adds a `LIST SUBQUERY` and a bloom
  filter whose probe runs for every row the scan visits, even with an empty list.
* **Deterministic measure.** SQLite's VM step count (`sqlite3_stmt_status(VM_STEP)`) of the claim of one run for an agent that
  already has 150 leased runs (the scan skips leased rows, which stay in the due index): `json_each` agents and busy list 2417,
  `agent = ?` and the busy list 2374, `agent = ?` and no busy list 1166. The activity and the push claim read the same either
  way (4391 against 4375; 53 against 37).
* **The fix.** `Sql::claim_due` holds four texts (one agent or a list, a busy list or none), `activity` and `push_claim` two
  (one agent or a list); `agent_match` chooses by the argument. The rules stay in the statement, the statement count stays 1.
  Case: `one_agent_and_many_agents_claim_and_count_alike`.
* **`renew_lease` and `release_lease` did not regress.** Same single `UPDATE` by id as before, minus the `BEGIN`/`COMMIT`; run
  side by side with the unchanged `239d16df` build they are equal or faster (release build, fastest of 400 calls: 6 against 30 µs
  and 7 against 27; debug build 11 to 17 against 30 to 66). The 36 to 70 of the first reading was the loaded machine.
* **What the measurements say.** The harness runs in a debug build, where the bundled SQLite is compiled with
  `-O0` (cargo's `OPT_LEVEL` reaches `cc`), so a plan that runs more opcodes shows 2 to 3 times larger there than in a release
  build. In a **release build** the fastest call (the harness prints a `min` column since phase D; a p50 moves 2x with the
  other agents' builds on the VM) of the phase C store was already below the pre-C one for `claim_due` (155 against 235-296 µs),
  `list_runs` (117-131 against 146-160), `activity` (263 against 318-330) and `push_claim` (120-134 against 161-232); with the
  fix `claim_due` is 140-160, `push_claim` 93-180, `list_runs` 92-99 (that statement is unchanged: noise of about 20%).
  In a debug build the claim stays slower than before phase C (fastest of 400: 340 to 450 against 150 to 190 µs) whatever the
  statement: the 150 leased rows are walked through the index with a table row each, and the form of the `UPDATE` does not
  change that (`id IN (subquery)`, `id = (subquery)`, `UPDATE .. FROM` and the two-step form are equal on the same file). A due
  index that carries `lease_until` would skip them; it is a schema version and not done here (a finding for the owner).

## Phase D: MongoDB and Redis built (2026-11-29)

### G1: `adam-store-mongodb` (`crates/adam-store-mongodb/src/lib.rs`)

Counted by `round_trip_tests` (`:2327`-`:2444`, the driver's command events, not a stand-in). **Round trips** before and after:

| Operation | Before | After | Where |
|---|---|---|---|
| `claim_due`, one run | `find`, `update`, `find` (up to 3 tries) | `findAndModify` | `:1401` |
| `claim_due`, n runs | 3 per try, up to 3 tries | n `findAndModify` (the last may be a miss) | `:1401` |
| `journal_put`, new | `insert`, `find` | `findAndModify` (upsert, `$setOnInsert` since phase G), `find` | `:1301` |
| `journal_put`, replay | `insert` (duplicate key), `find` | `findAndModify` | `:1301` |
| `push_put`, new or replaced | `find`, `findAndModify`, `insert` on a miss, `find` (3 or 4) | `findAndModify` (upsert), `find` | `:1578` |
| `activity` | `count`, `find` | `aggregate` | `:1529` |

* **Claim: `findOneAndUpdate` per run, not a pipeline `updateMany` with a token.** `updateMany` has no limit, so a bounded claim
  needs a candidate read first (the old shape, and its retry loop for candidates another worker took); `findOneAndUpdate` sorted
  by `(sched_at, _id)` picks, re-checks the filter under the document's lock and returns the document, so exclusivity needs no
  token and no read-back. The cost is one operation per run claimed; a claim of one is one operation, the common case.
  `lease_token` is no longer written by a claim (the field stays created null and cleared by a release).
* **Journal append: upsert, then check.** `$setOnInsert` (phase G; phase D used a pipeline with `$cond` on a missing `name`, values under
  `$literal`) fills the fields only when the entry is new, asked for the document *before*: `null` is a write by this call, a document is the earlier writer. Two first
  writers that both miss get a duplicate key on the upsert and go round once (documented MongoDB behaviour of concurrent
  upserts, *unverified* against the manual; the tests do not reach it). **A `$merge` from the runs collection was considered
  and refused:** it checks the run and writes in one stage, but the read and the write are not atomic, so a purge between them
  leaves an orphan; write-then-check is airtight because a purge **tombstones the run before it deletes the journal**: the
  check sees the tombstone (the writer removes its entry) or the purge's delete comes after the write. The check is the second
  operation; one operation is not possible without a transaction.
* **Left as it was:** `commit_run` (the body's compensation, ADR decision 4), `purge_finished` (a maintenance loop of eight
  operations per batch of `PURGE_BATCH`: it needs the tombstone, then the children, then the runs, in that order, which is its
  correctness), `put_blob`, `sweep_blobs`, `gc_body`, `push_claim_due` (already one `findOneAndUpdate` per config),
  `push_commit` (one on success).
* Floors: pipeline updates and `$set` in them need MongoDB 4.2, `$merge` is not used; the CI matrix runs 5.0 and 8.0. Run here: 8.0.4.

### M1 for MongoDB: the audience limit (`crates/adam-store-mongodb/src/memory.rs`)

**Replaced in phase E.** Phase D's design (slots in a second collection, a 60 s `SLOT_GRACE`, a seed and a reconcile) is **gone**; see [phase E](#phase-e-mongodb-memory-in-one-document-and-the-pgmq-path-2026-11-29) for the layout that replaced it. The phase D mutation rows that name the grace, the seed and the reconcile are history.

### D1: `adam-memory-redis` (`crates/adam-memory-redis/src/lib.rs`)

`RECORD` (`:90`) and `RETIRE` (`:116`) are the two scripts, `RedisMemory::run` (`:229`) the one call; `recall` (`:285`) is one
`HVALS`; `connection` (`:207`) is the shared multiplexed connection (dropped on a connection error). `redis::Script` is
`EVALSHA` with `SCRIPT LOAD` on `NOSCRIPT` (the crate's own behaviour: it loads then calls again, not an `EVAL` fallback; the
effect is the same), the `script` feature joins the workspace's `redis`, `sha1_smol` joins `Cargo.lock`. The single key is in
`KEYS` (cluster-safe: *unverified* on a cluster, there is none here). The scripts count with `cjson` and edit the stored text by
plain replacement (`created`, and `state`, `retired_at`, `updated`), because Redis's Lua JSON encodes an empty list as an object.
A script that does not find the text it expects answers `Corrupt`. Run: Redis 7.0.15. Cases (`tests/redis.rs`):
`sixteen_writers_on_one_audience_stay_within_its_limit` (`:141`), `a_flushed_script_cache_is_loaded_again` (`:177`),
`the_scripts_keep_the_stored_lesson_whole` (`:210`), and the 17 conformance cases.

### Mutations run (each edit made alone, then the crate's suite)

| Mutation | Failing cases |
|---|---|
| (Mongo memory) the pipeline's `$size` limit test removed | `sixteen_writers_on_one_audience_stay_within_its_limit`, `a_full_audience_refuses_another_lesson`, `a_full_audience_refuses_a_revived_lesson`, `a_slot_without_a_lesson_converges`, `lessons_without_an_audience_document_are_counted` |
| (Mongo memory) the "root cause already holds a slot" test removed | `sixteen_writers_of_one_root_cause_leave_one_lesson` |
| (Mongo memory) seeding removed | every case that records (no claim ever succeeds) |
| (Mongo memory) the grace made unreachable / the backed set ignored | `a_slot_without_a_lesson_converges`, `sixteen_writers_on_one_audience_stay_within_its_limit` / `lessons_without_an_audience_document_are_counted` |
| (Mongo memory) no reconcile; `retire` does not free the slot | `a_slot_without_a_lesson_converges`; `a_retired_lessons_slot_is_freed_by_retiring_again` and two conformance cases |
| (Mongo store) the journal's fill-if-absent removed (a replay overwrites) | `journal_first_writer_wins`, `journal_concurrent_writers_agree`, `a_journal_entry_is_one_write_and_one_check` |
| (Mongo store) no run check after the journal write / the push put | `journal_requires_run`, `push_put_requires_the_run` and their round-trip cases |
| (Mongo store) the activity counts every lease; the pinned claim does not set the owner | `activity_counts_a_claimed_run_and_reports_the_next_schedule`; five pinned cases |
| (Mongo store) the claim without its lease condition | the suite does not finish: the claim leases one run `limit` times (stopped after a timeout) |
| (Redis) the limit check removed; retired lessons counted as served | `a_full_audience_refuses_another_lesson`, `a_full_audience_refuses_a_revived_lesson`, `sixteen_writers_on_one_audience_stay_within_its_limit`; the first two |
| (Redis) the creation time not kept; the retirement keeps the state | `a_record_lands_once_for_one_key`, `a_retired_lesson_is_kept_and_not_served`, `the_scripts_keep_the_stored_lesson_whole`; four conformance cases and `a_flushed_script_cache_is_loaded_again` |

### Run in phase D

`cargo test -p adam-store-mongodb --features memory --no-fail-fast` against a standalone `mongod` 8.0.4 (tarball in a scratch
directory, not installed; **5.0 was not run**, CI does): unit 30, conformance 90, memory 21, all pass.
`cargo test -p adam-memory-redis` against `redis-server` 7.0.15: conformance 17, redis 6, all pass. SQLite: unit 1, conformance 84,
process 2, rules 14, schema 4. The workspace gates are in the pull request.

### Deviations (2026-11-29)

* **The SQLite regression was largely measurement.** See [the section above](#phase-d-sqlite-the-claim-regression-2026-11-29): the
  statement forms were fixed (a claim is half the VM steps), but in a release build the phase C store was already no slower.
* **Journal and push put stay two operations** (write, check), by the purge's order, not one (the survey's hope of a "conditional
  upsert"): a transaction would be needed, and a `$merge` guard is not airtight (above).
* **Redis: `Script`, not a hand-written `EVAL` fallback**, and no `FUNCTION`.
* **MongoDB memory gained a collection** (`<collection>_audiences`) and a 60-second assumption; the owner may prefer lessons
  embedded in the audience document (no windows, no grace; a migration of old documents and a 16 MiB bound that 128 lessons of
  a few KiB stay far under). That is one change of `memory.rs`.

## Phase E: MongoDB memory in one document, and the pgmq path (2026-11-29)

### MongoDB memory: the lessons of an audience are one document (`crates/adam-store-mongodb/src/memory.rs`)

The owner (financial sector: no missing or wrong information under races) asked for phase D's "For the owner" alternative, so the
time-based assumption is gone. `{_id: "aud:<scope len>:<scope><audience>", scope, audience, wrote, lessons: [Lesson...]}` in the one
collection; nothing else.

| Operation | One server operation | How |
|---|---|---|
| `record` | `findOneAndUpdate` upsert, `UpdateModifications::Pipeline`, `ReturnDocument::After` | stage 1 `$set`: `wrote` = this call's uuid token if **accepted** (the root cause already serves, or fewer than `lessons_per_audience` serve), else the old `wrote`; stage 2 `$set`: `lessons` changes only where `wrote == token`: the lesson of the root cause is replaced (its `created` kept, a retired one served again), after dropping the oldest-written retired lesson if the others already number twice the limit. The caller reads the answer from the returned document: its token is in `wrote` or the audience is full (`AudienceFull`) |
| `recall` | `find_one` with projection `{lessons: 1}` | served ones filtered and sorted in Rust (`adam_memory::sort_lessons_newest_first`) |
| `retire` | `findOneAndUpdate` (filter `lessons.root_cause`), pipeline `$map` | the one lesson is merged to `retired` unless it is; no match is `LessonNotFound` |

Why there is no window: the decision and the write are in one pipeline on one document, and MongoDB applies a write to one
document atomically, so a refused write changes nothing (`a_refused_record_changes_nothing`), two retirements of one lesson leave
one timestamp (`sixteen_writers_of_one_root_cause_leave_one_lesson`), and a crash cannot fall between two calls because there are
not two. Two first writers of one audience both upsert; the loser gets a duplicate key and goes round (at most three attempts).

**Bound.** Served lessons: the limit, refused, never evicted. Stored lessons: twice the limit, then the oldest-written retired one
is dropped (a retired lesson is history: `retire` of an evicted one is `LessonNotFound`; this is a behaviour of the adapter, not the
port, and is documented in the module page). Size: the default bounds make a lesson a few KiB (field 1 KiB; 16 anchors, 16
sources), so 256 lessons are under 16 MiB (the worst case at the default bounds is about 40 KiB a lesson, 10 MiB); raised bounds
can pass the BSON limit, which MongoDB refuses as a `Backend` error: fail closed, no silent loss.

**Migration, chosen: break, documented** (README of the crate). Nothing is in production (the owner, 2026-11-29); a fold of the
old documents on first touch would be a second write path to prove, and the old `_id` (starts with a digit) cannot collide with
the new (`aud:`). Removed: `SLOT_GRACE`, `AUDIENCES_SUFFIX`, the seed, the reconcile.

Cases (`tests/memory.rs`, 22 with the conformance ones): `sixteen_writers_on_one_audience_stay_within_its_limit` (limit 4, five
audiences, repeated: 4 stored, 12 `AudienceFull`), `sixteen_writers_of_one_root_cause_leave_one_lesson`,
`records_retirements_and_revivals_race_within_the_limit` (12 tasks of record, retire and revive; served never above the limit),
`retired_lessons_are_bounded_and_served_ones_are_never_evicted`, `a_refused_record_changes_nothing`,
`a_full_audience_accepts_the_rewrite_of_a_served_lesson`. Deleted: the four that tested slot reconciliation, the seed and the
retire-crash window.

Mutations (each alone, then `cargo test -p adam-store-mongodb --features memory --test memory`, `mongod` 8.0.4):

| Mutation | Failing cases |
|---|---|
| the `$lt` limit test made unreachable | `sixteen_writers_on_one_audience_stay_within_its_limit`, `records_retirements_and_revivals_race_within_the_limit`, `a_refused_record_changes_nothing`, `a_full_audience_refuses_another_lesson`, `a_full_audience_refuses_a_revived_lesson` |
| the "root cause already serves" branch removed (first run: survived) | `a_full_audience_accepts_the_rewrite_of_a_served_lesson` (added after the survivor) |
| the eviction of a retired lesson disabled | `retired_lessons_are_bounded_and_served_ones_are_never_evicted` |
| `created` not kept from the existing lesson | 17 cases (the stored lesson no longer parses; a stricter check than needed) |
| `retire` rewrites an already retired lesson | `a_retired_lesson_is_kept_and_not_served`, `sixteen_writers_of_one_root_cause_leave_one_lesson` |

Run: `cargo test -p adam-store-mongodb --features memory`: unit 30, conformance 90, memory 22, all pass, five repeats of the memory
suite. Floor: pipeline updates (4.2); **5.0 not run**, CI does.

### Q1: the pgmq write path (`crates/adam-store-postgres/src/queued.rs`, feature `pgmq`)

**Built: the commit and the journal append through the queue; the rest direct.** The smallest complete slice, by the brief: the two
writes that carry a run's life (every step is a journal append, every turn a commit), with the whole machinery (settings, fail-closed
start, results, consumers, wait, retry), so a further write is one `Op` variant, one args struct and one decode line.
**Left direct, and what it would take:** `create_run`, `claim_due`, `renew_lease`, `release_lease`, `push_put`, `push_delete`,
`push_claim_due`, `push_commit`, `purge_finished`, `purge_blobs`, `put_blob`, `gc_body`. The claim and the leases are
latency-sensitive and use `SKIP LOCKED` already (a queue in front of a claim would add a hop for no order it lacks); `create_run` is
the next write to move (one statement, the same decode as a commit's metadata, `AlreadyExists` and `ConversationBusy` through the
shared `map_write_code`).

| Piece | As built |
|---|---|
| Setting | `PgStore::with_write_path(WritePath::{Direct,Queue})`; the host (`adam-service`, `database.rs`) reads `ADAM_STORE_WRITE_PATH` (`direct` default; another value is a configuration problem, exit 78); `adam-service`'s feature `pgmq` passes the crate feature through, and the shipped binaries do not enable it |
| Fail closed | `Queue` without the crate feature is `InvalidInput` at `with_write_path` (exit 78); `migrate()` in queue mode is `InvalidInput` when `pgmq.send`, `read`, `archive` or `create` is missing; a queued write on a store never migrated is `InvalidInput` |
| Queues | `<prefix>w0`..`<prefix>w{N-1}`, N = `WriteQueueSettings::queues` (default 4, 1 to 16), `pgmq.create` (idempotent) under an advisory lock at `migrate`; queue = `(hi64 ^ lo64 of the run id) % N`, the same in every process |
| Message | `{op: "commit"|"journal", key: <uuid v4 per call>, run, args}`; `args` are the function's arguments (`CommitArgs`, `JournalArgs`; an absent head is `head_set: false`, not a JSON `null`) |
| Consumer | one tokio task per queue per store process (weak reference to the store; aborted when the last clone drops). **One transaction:** `pgmq.read(queue, vt, 1)`, `pg_advisory_xact_lock` of the key, `SELECT 1` from the results (an answered key is only archived), a **savepoint** around the call of **the same statement the direct path runs** (wrapped in `to_jsonb`), the answer inserted (`ON CONFLICT DO NOTHING`) and `pgmq.archive`. A refusal (an `AD` code, `23505`, `23503`, `22P05`, `22021`) is recorded as the answer after the savepoint rolls back; any other error rolls back the savepoint and **commits the read** (so `read_ct` counts and the message waits out its visibility timeout), and the fifth read records it (`ADQ00`, class `Internal`) |
| Results | `<prefix>write_result (key uuid pk, op, run_id, result jsonb, error jsonb, created_at)`, a check that exactly one of `result`, `error` is set; made at `migrate` in queue mode, **not** by the schema migration (schema version 13 and every golden unchanged); rows older than an hour are deleted by queue 0's consumer every five minutes |
| Caller | `pgmq.send`, then poll the result row joined to `jsonb_to_record(result)`, which gives a real `tokio_postgres::Row`, so `run_metadata_from_row`, `entry_from_row` and `decode(&row, "outcome")` are the direct path's own code; 2 ms doubling to 50 ms, woken at once by a consumer of the same process (`Notify`, `enable()` before the poll); `wait_timeout` (30 s) is an ambiguous `Transient` backend error |
| Errors | a recorded refusal is mapped by `recorded_write_error` (`refusal` for `AD` codes, `map_write_code` for the rest, shared with `map_write_err`, which is the direct path's mapping refactored, not changed) |

**Deviations from the survey above (2026-11-29).** (1) **The read is inside the apply transaction**, not a committed read followed
by a second transaction. The survey's form leaves a message invisible for the visibility timeout whenever a consumer dies between
its read and its transaction (a test runtime that ends, a restart), which stalls the caller for 30 s; read-inside rolls the read back
with the write (a failure that is not a refusal is the exception: it commits the read on purpose, to count it), so a killed consumer's message is visible again at once, and the row lock `pgmq.read` takes (`FOR UPDATE SKIP
LOCKED`) keeps a second consumer off it meanwhile. The visibility timeout (`WriteQueueSettings::visibility_timeout`, 30 s) is the
backstop for a consumer that is not this crate's, or that commits its read and stalls. (2) **The result key is per call, not the write
key.** A caller that times out retries with the same write key, which sends a second message; the function answers `replayed` (K1)
with the recorded record, and a commit with no write key is the version's compare (`conflict`). The result table needs no
write-key lookup, and a reused write key can never read an older answer. (3) **No `LISTEN`/`NOTIFY`** between processes: the poll
is the truth and answers within 50 ms; only a consumer in the same process wakes a waiter early. (4) No FIFO or message-group read:
`pgmq.read_grouped` exists in 1.13.2 but is unneeded (the order is the function's).

**pgmq facts.** *Verified 2026-11-29*, source `https://github.com/pgmq/pgmq` at the tag `v1.13.2`, `pgmq-extension/sql/pgmq.sql`
(sha256 `35917a3c256ff13bbeced16852f92cbbc81531529a7ca611bef4376093d593bf`, identical to `main` that day), its `README.md` and
`pgmq-extension/pgmq.control`, and by running it:

* SQL-only install is `psql -f pgmq-extension/sql/pgmq.sql` (README, "SQL Only"); the file creates the schema `pgmq` when the extension
  is absent. **The extension route needs a shared library** (`module_pathname = '$libdir/pgmq'`, `default_version = '1.13.2'`), which
  settles the ADR's open question; the SQL-only route needs none.
* The calls used: `pgmq.create(queue text)` (idempotent: the second call raises NOTICEs "already exists, skipping", observed);
  `pgmq.send(queue text, msg jsonb)` returns the message id (`bigint`); `pgmq.read(queue text, vt integer, qty integer, conditional
  jsonb DEFAULT '{}')` selects `WHERE vt <= clock_timestamp() ... ORDER BY msg_id LIMIT qty FOR UPDATE SKIP LOCKED`, sets `vt = now + vt
  seconds` and `read_ct + 1`, and returns `msg_id, read_ct, enqueued_at, last_read_at, vt, message, headers`; `pgmq.archive(queue text,
  msg_id bigint)` returns a boolean (a second archive of an id is `false`) and moves the row to `pgmq.a_<queue>`; the tables are
  `pgmq.q_<queue>` and `pgmq.a_<queue>`, the name lower-cased, `$ ; -- '` refused. Queue names are used up to 43 characters here (the
  prefix is at most 40 plus `w` and two digits); pgmq's own limit was not read.
* "Guaranteed 'exactly once' delivery of messages to a consumer within a visibility timeout" is the README's wording (its line 17 and
  the vt section): a message not archived within the timeout is read again.
* Run on **PostgreSQL 16.15** here (the local server, with the schema shim of the earlier phases). **Not run on 18.7**: the CI job
  `postgres-pgmq` does it. The README names `ghcr.io/pgmq/pg18-pgmq` images, which suggests 18 is supported (*unverified* beyond that).
* *Unverified:* the behaviour of the queue path under a transaction-mode pooler (ADR 0092): everything is inside one transaction, which
  a pooler keeps on one server connection, but nothing here ran through one; the advisory lock is the transaction-scoped form for this
  reason.

**Tests.** `tests/queue.rs` and `tests/conformance.rs` with `ADAM_STORE_WRITE_PATH=queue` (CI job `postgres-pgmq`: pgmq 1.13.2 installed
from the tag by hash, then both). Cases: `the_queue_path_refuses_to_start_without_pgmq` (a fresh database without pgmq: `migrate` is
`InvalidInput` naming pgmq, and a queued write before it is refused), `a_queued_write_answers_what_the_direct_path_answers`,
`a_refusal_is_the_direct_paths_error` (`NonDeterminism`, `NotFound` for both writes, `Conflict`),
`sixteen_queued_committers_have_one_winner` (five rounds), `sixteen_queued_appenders_agree_on_the_first_entry`,
`a_timeout_is_ambiguous_and_the_retry_gets_the_recorded_result` (the run's row lock holds the consumer inside the function; the caller's
400 ms wait ends `Transient`; after the lock goes, the retry with the same write key is `version 2` and the run stays at 2),
`a_consumer_killed_mid_write_is_redelivered_and_the_write_applies_once` (the test holds the key's advisory lock, so a consumer reads the
message and stalls; `pg_terminate_backend` kills it twice; the message comes back each time; after the lock is released the journal
has one entry and one answer), `a_duplicate_delivery_applies_once` (the same key sent again carrying a *different* write: archived, not
applied) and `two_copies_of_one_message_race_and_apply_once` (five rounds), `a_message_that_keeps_failing_is_given_up_after_five_reads` (a status the table's check rejects, `visibility_timeout` 1 s: the answer is
`ADQ00`, `read_ct` 5, the run unchanged), plus the setting cases. The conformance cases of every
`*_conformance!` macro run through the queue; each test's own store starts its own consumers on the same queues, so every case is also
a multi-consumer case.

**Mutations (each alone, then `cargo test -p adam-store-postgres --features pgmq --test queue`):**

| Mutation | Failing cases |
|---|---|
| the answered-key check removed (a duplicate calls the function) | `a_duplicate_delivery_applies_once` |
| the message not archived | `a_queued_write_answers_what_the_direct_path_answers`, `a_duplicate_delivery_applies_once` |
| the answer not inserted | eight of eleven (every case that waits for an answer) |

*Not run as a mutation:* removing the advisory lock (the function's own rules make a concurrent duplicate a no-op, so the cases pass; the
lock keeps a duplicate from calling the function at all) and a second consumer on one queue (every conformance case already runs with
several, and the function's compare is the L1 mutation list above, which `sixteen_queued_committers_have_one_winner` shares with the direct
`concurrency.rs` case; that it fails the queued case too was not run).

## Phase F: the final B1, before ADR 0094 and after phase E (2026-11-29)

Every number here is **PostgreSQL 18.7** (the image of `compose.yaml`, pinned by digest, run in podman with
`shared_preload_libraries=pg_stat_statements`), **MongoDB 8.0**, **Redis 8.2** (AOF on), SQLite bundled, all in a **release
build** (`cargo test --release`; phase D found the debug SQLite misleading) on one 4 vCPU VM that other builds shared, so a p50 moves
up to 2x between two runs. Each cell is the **best of two runs** (the lower p50, the lower min); read **min**, the fastest call, where
the noise is high, and read a latency only where a count changed. The statements and commands do not depend on the load.

* **Before** is `9ad5b053` (`main` before this branch; for SQLite `239d16df`, the harness and the trace hook on the unchanged store),
  built from a `git archive` into its own target directory with the same harness files (PostgreSQL's from `cf1091a2` plus the min
  column; the MongoDB and Redis harnesses are new in this phase and run on both trees). **After** is the branch at phase E.
  The harnesses are `tests/baseline.rs` of each adapter, `crates/adam-store-mongodb/tests/memory_baseline.rs` and
  `crates/adam-memory-redis/tests/baseline.rs`; `ADAM_B1_N` is 500 (PostgreSQL, SQLite) or 300 (MongoDB, Redis).
* **PostgreSQL** counts the statements the server executes per call (`pg_stat_statements`, `track = top` set on the database: with
  `track = all` a function's inner statements would be counted too). `ADAM_B1_ASSERT=1` passed: no operation is above one statement;
  the `0` of the non-determinism row is one failed statement, which `pg_stat_statements` does not record. The suite runs with
  `track = all` configured on the shared server, which is why the measurement used its own database.
* **SQLite** counts the statements SQLite starts (`trace_v2`, `BEGIN` and `COMMIT` counted, a trigger's statements not).
* **MongoDB** counts the commands the driver starts (command events, `hello`, `ping` and `endSessions` ignored).
* **Redis** counts the calls the client sends (`evalsha` is one, whatever the script does inside) and, in the harness's own output, the
  commands the server ran (a record is four inside its script: `HVALS`, `HSET` and the reads).

### PostgreSQL (direct path)

| operation | stmts before | stmts after | p50 before (µs) | p50 after (µs) | min before (µs) | min after (µs) |
|---|---:|---:|---:|---:|---:|---:|
| create_run | 1 | 1 | 493 | 553 | 268 | 299 |
| load_run | 1 | 1 | 109 | 114 | 91 | 91 |
| load_head | 1 | 1 | 110 | 107 | 81 | 83 |
| run_header | 1 | 1 | 109 | 99 | 91 | 88 |
| open_run_for_conversation | 1 | 1 | 118 | 105 | 98 | 90 |
| lease_until | 1 | 1 | 110 | 96 | 72 | 84 |
| commit_run: headless | 1 | 1 | 641 | 602 | 291 | 336 |
| commit_run: parked with a wake time | 1 | 1 | 710 | 712 | 299 | 390 |
| commit_run: conflict (stale version) | 2 | 1 | 228 | 439 | 165 | 236 |
| commit_run: missing run | 2 | 1 | 216 | 122 | 182 | 108 |
| commit_run: with a head | 4 | 1 | 964 | 568 | 608 | 344 |
| commit_run: head and first body (8 rows) | 7 | 1 | 1691 | 1036 | 1081 | 696 |
| commit_run: head and body append (1 row) | 7 | 1 | 1721 | 1077 | 1078 | 681 |
| commit_run: two blob references | 5 | 1 | 1185 | 819 | 704 | 441 |
| journal_put: a new entry | 1 | 1 | 442 | 558 | 227 | 296 |
| journal_put: a replay (same name) | 2 | 1 | 225 | 489 | 181 | 259 |
| journal_put: another name (non-determinism) | 2 | 0 | 226 | 197 | 187 | 84 |
| journal_get | 1 | 1 | 103 | 98 | 91 | 65 |
| journal_list (all entries of the run) | 1 | 1 | 1185 | 1118 | 726 | 718 |
| claim_due (limit 1) | 1 | 1 | 1296 | 1323 | 751 | 882 |
| claim_due (pinned, limit 1) | 1 | 1 | 1300 | 1244 | 783 | 849 |
| renew_lease | 1 | 1 | 400 | 449 | 226 | 209 |
| release_lease | 1 | 1 | 105 | 109 | 81 | 78 |
| activity | 1 | 1 | 898 | 1032 | 771 | 780 |
| list_runs (prefix, page of 20) | 1 | 1 | 187 | 154 | 167 | 82 |
| count_runs (prefix) | 1 | 1 | 123 | 44 | 94 | 38 |
| push_put (replace) | 1 | 1 | 512 | 503 | 266 | 232 |
| push_list | 1 | 1 | 99 | 26 | 89 | 21 |
| push_claim_due (limit 1) | 1 | 1 | 582 | 800 | 361 | 410 |
| push_commit | 1 | 1 | 476 | 668 | 285 | 337 |
| push_delete | 1 | 1 | 295 | 465 | 166 | 143 |
| put_blob (4 KiB, new) | 1 | 1 | 497 | 496 | 252 | 235 |
| blob_stored | 1 | 1 | 100 | 60 | 71 | 21 |
| get_blob (4 KiB) | 1 | 1 | 118 | 100 | 91 | 27 |
| body_list (50 rows) | 1 | 1 | 165 | 166 | 138 | 102 |
| gc_body (nothing to collect) | 1 | 1 | 121 | 367 | 94 | 160 |
| purge_finished (5 finished runs per call) | 2 | 1 | 855 | 834 | 489 | 463 |
| purge_blobs (nothing old enough) | 1 | 1 | 106 | 124 | 94 | 100 |
| memory record (a new lesson) | – | 1 | – | 568 | – | 332 |
| memory recall (one lesson) | – | 1 | – | 102 | – | 89 |
| memory retire (already retired) | – | 1 | – | 503 | – | 295 |

A commit with a head 4 to 1 statements and 0.61 to 0.34 ms min; with a head and a body 7 to 1 and 1.08 to 0.70 ms; with blob
references 5 to 1; a stale or missing run 2 to 1; a replay 2 to 1; `purge_finished` 2 to 1. Every other count was one and stays one
(R1 changed their form, not their count). Where the count did not move, the latency is within the noise (a p50 of a single-statement
read moves from 99 to 114 µs both ways); the clear exceptions are that `gc_body` costs more (a function call and its `FOR` locks, 94
to 160 µs min) and a headless commit's min is 0.29 to 0.34 ms (the row lock and the write key). Reads that are `STABLE` functions
(`count_runs`, `push_list`, `blob_stored`, `get_blob`) read faster in this run; the cause is *unverified* (the plan is cached, the call
is one `SELECT`), treat it as noise until a second machine confirms.

### PostgreSQL, the queue path (Q1) against the direct path, the commit and the journal append only

| operation | direct p50 (µs) | queue p50 (µs) | direct p99 (µs) | queue p99 (µs) | direct min (µs) | queue min (µs) | server statements, queue |
|---|---:|---:|---:|---:|---:|---:|---:|
| commit_run: headless | 602 | 5095 | 1640 | 8536 | 336 | 3250 | 17 |
| commit_run: parked with a wake time | 712 | 5198 | 1357 | 9610 | 390 | 3589 | 16 |
| commit_run: conflict (stale version) | 439 | 4587 | 1038 | 7390 | 236 | 3351 | 18 |
| commit_run: missing run | 122 | 4805 | 257 | 7997 | 108 | 3594 | 16 |
| commit_run: with a head | 568 | 5043 | 1352 | 12396 | 344 | 3760 | 16 |
| commit_run: head and first body (8 rows) | 1036 | 5843 | 2675 | 10831 | 696 | 4011 | 16 |
| commit_run: head and body append (1 row) | 1077 | 5411 | 2441 | 9083 | 681 | 3763 | 16 |
| commit_run: two blob references | 819 | 6339 | 2362 | 12635 | 441 | 3480 | 16 |
| journal_put: a new entry | 558 | 5345 | 1164 | 10441 | 296 | 3391 | 17 |
| journal_put: a replay (same name) | 489 | 5520 | 1562 | 17123 | 259 | 3739 | 16 |
| journal_put: another name (non-determinism) | 197 | 5939 | 558 | 11707 | 84 | 3094 | 13 |

Reading: **the queue adds 4 to 6 ms to the median (5 to 9x) and 3 to 3.5 ms to the fastest call**, and the p99 goes from 0.3-2.7 ms to
7-17 ms. The server executes 13 to 18 statements per queued write (send, the poll, the consumer's read, the advisory lock, the answer
check, the function, the answer insert, the archive, `BEGIN` and `COMMIT`) against one. The direct path is the default and passes the
same conformance suite; what the queue buys is the order of arrival of one run's writes, which the row lock and the version compare
already give, and it is the decision of the owner whether that is worth these numbers (decision 3 of the people page).

### SQLite

| operation | stmts before | stmts after | p50 before (µs) | p50 after (µs) | min before (µs) | min after (µs) |
|---|---:|---:|---:|---:|---:|---:|
| create_run | 5 | 1 | 77 | 45 | 37 | 21 |
| load_run | 1 | 1 | 27 | 21 | 15 | 7 |
| load_head | 1 | 1 | 31 | 27 | 12 | 7 |
| run_header | 1 | 1 | 29 | 25 | 10 | 7 |
| open_run_for_conversation | 1 | 1 | 39 | 27 | 19 | 8 |
| lease_until | 1 | 1 | 20 | 25 | 7 | 6 |
| commit_run: headless | 5 | 1 | 71 | 57 | 42 | 29 |
| commit_run: parked with a wake time | 5 | 1 | 74 | 59 | 36 | 29 |
| commit_run: conflict (stale version) | 3 | 2 | 34 | 58 | 14 | 12 |
| commit_run: missing run | 3 | 2 | 32 | 54 | 12 | 15 |
| commit_run: with a head | 5 | 1 | 90 | 55 | 46 | 25 |
| commit_run: head and first body (8 rows) | 15 | 5 | 224 | 151 | 89 | 53 |
| commit_run: head and body append (1 row) | 8 | 5 | 287 | 404 | 67 | 74 |
| commit_run: two blob references | 7 | 4 | 95 | 136 | 59 | 92 |
| journal_put: a new entry | 3 | 1 | 34 | 66 | 15 | 48 |
| journal_put: a replay (same name) | 4 | 1 | 35 | 52 | 14 | 15 |
| journal_put: another name (non-determinism) | 4 | 2 | 37 | 35 | 15 | 15 |
| journal_get | 1 | 1 | 30 | 24 | 9 | 5 |
| journal_list (all entries of the run) | 1 | 1 | 676 | 480 | 383 | 402 |
| claim_due (limit 1) | 5 | 1 | 86 | 169 | 38 | 90 |
| claim_due (pinned, limit 1) | 5 | 1 | 96 | 163 | 55 | 91 |
| renew_lease | 3 | 1 | 15 | 38 | 11 | 6 |
| release_lease | 3 | 1 | 16 | 37 | 10 | 6 |
| activity | 1 | 1 | 635 | 386 | 421 | 336 |
| list_runs (prefix, page of 20) | 1 | 1 | 168 | 126 | 91 | 95 |
| count_runs (prefix) | 1 | 1 | 43 | 19 | 18 | 8 |
| push_put (replace) | 4 | 1 | 206 | 63 | 101 | 34 |
| push_list | 1 | 1 | 29 | 36 | 14 | 19 |
| push_claim_due (limit 1) | 5 | 1 | 95 | 130 | 48 | 77 |
| push_commit | 3 | 1 | 97 | 38 | 55 | 18 |
| push_delete | 3 | 1 | 36 | 26 | 18 | 12 |
| put_blob (4 KiB, new) | 3 | 1 | 39 | 42 | 26 | 19 |
| blob_stored | 1 | 1 | 13 | 29 | 7 | 5 |
| get_blob (4 KiB) | 1 | 1 | 12 | 22 | 8 | 4 |
| body_list (50 rows) | 1 | 1 | 49 | 103 | 40 | 45 |
| gc_body (nothing to collect) | 3 | 1 | 16 | 33 | 13 | 31 |
| purge_finished (5 finished runs per call) | 24 | 24 | 121 | 74 | 82 | 30 |
| purge_blobs (nothing old enough) | 3 | 1 | 11 | 34 | 7 | 27 |

Statements fell where the code spent them (create 5 to 1, headless commit 5 to 1, claim 5 to 1, a lease call 3 to 1, a push claim 5 to 1,
a journal append 3 to 1, a first body 15 to 5). **A finding: in this run the claim got slower**, 38 to 90 µs min (`claim_due`) and 48 to 77
(`push_claim_due`), although it is one statement instead of five: the claim now walks the due index past the leased rows (phase D's
analysis) and the old five statements ran against a smaller scan. A due index that carries `lease_until` would skip them; it is a
schema version and not done. `renew_lease` and `release_lease` read slower at p50 and equal or faster at min (the p50 of a 6 µs call is the
machine). The p99 of a SQLite call is the WAL checkpoint.

### MongoDB (store)

| operation | cmds before | cmds after | p50 before (µs) | p50 after (µs) | min before (µs) | min after (µs) |
|---|---:|---:|---:|---:|---:|---:|
| create_run | 1 | 1 | 223 | 214 | 165 | 162 |
| load_run | 1 | 1 | 244 | 193 | 148 | 149 |
| load_head | 2 | 2 | 483 | 395 | 365 | 308 |
| run_header | 1 | 1 | 227 | 208 | 178 | 152 |
| open_run_for_conversation | 1 | 1 | 226 | 212 | 157 | 154 |
| lease_until | 1 | 1 | 196 | 216 | 130 | 85 |
| commit_run: headless | 2 | 2 | 1579 | 1468 | 1098 | 954 |
| commit_run: parked with a wake time | 2 | 2 | 1544 | 1345 | 1045 | 951 |
| commit_run: conflict (stale version) | 1 | 1 | 675 | 543 | 391 | 325 |
| commit_run: missing run | 1 | 1 | 546 | 451 | 278 | 265 |
| commit_run: with a head | 2 | 2 | 1939 | 1272 | 1010 | 931 |
| commit_run: head and first body (8 rows) | 4 | 4 | 3124 | 2637 | 2066 | 1721 |
| commit_run: head and body append (1 row) | 4 | 4 | 2968 | 2311 | 1946 | 1453 |
| commit_run: two blob references | 3 | 3 | 2126 | 1839 | 1423 | 1283 |
| journal_put: a new entry | 2 | 2 | 1041 | 1216 | 567 | 855 |
| journal_put: a replay (same name) | 2 | 1 | 945 | 497 | 479 | 292 |
| journal_put: another name (non-determinism) | 2 | 1 | 605 | 358 | 404 | 294 |
| journal_get | 1 | 1 | 184 | 166 | 148 | 134 |
| journal_list (all entries of the run) | 2 | 2 | 3763 | 3737 | 2925 | 3016 |
| claim_due (limit 1) | 3 | 1 | 2658 | 914 | 1625 | 585 |
| claim_due (pinned, limit 1) | 3 | 1 | 2878 | 949 | 1738 | 583 |
| renew_lease | 1 | 1 | 570 | 543 | 242 | 247 |
| release_lease | 1 | 1 | 497 | 585 | 200 | 269 |
| activity | 2 | 1 | 4138 | 3524 | 3234 | 3080 |
| list_runs (prefix, page of 20) | 1 | 1 | 1193 | 1062 | 784 | 744 |
| count_runs (prefix) | 1 | 1 | 944 | 889 | 640 | 594 |
| push_put (replace) | 3 | 2 | 2072 | 1331 | 1228 | 599 |
| push_list | 1 | 1 | 687 | 350 | 366 | 193 |
| push_claim_due (limit 1) | 1 | 1 | 1585 | 1389 | 1053 | 972 |
| push_commit | 1 | 1 | 801 | 691 | 435 | 407 |
| push_delete | 1 | 1 | 200 | 358 | 157 | 158 |
| put_blob (4 KiB, new) | 1 | 1 | 199 | 243 | 147 | 147 |
| blob_stored | 1 | 1 | 189 | 284 | 151 | 149 |
| get_blob (4 KiB) | 1 | 1 | 161 | 287 | 138 | 153 |
| body_list (50 rows) | 1 | 1 | 1194 | 1298 | 696 | 797 |
| gc_body (nothing to collect) | 1 | 1 | 398 | 242 | 197 | 191 |
| purge_finished (5 finished runs per call) | 9 | 9 | 6159 | 6510 | 3086 | 3015 |
| purge_blobs (nothing old enough) | 1 | 1 | 383 | 260 | 192 | 183 |

The claim 3 to 1 commands (2.7 to 0.9 ms p50, 1.6 to 0.59 ms min), a journal replay and a non-determinism 2 to 1, `push_put` 3 to 2,
`activity` 2 to 1. A new journal entry stays at two commands (the upsert, then the check that its run lives, never a transaction) and
reads slower at min (0.57 to 0.86 ms: an update pipeline with an upsert costs more than a plain insert). `commit_run` is unchanged
(the body's compensation stays, decision 4), as are `purge_finished` (a maintenance loop of nine commands per batch) and the reads.

### MongoDB (memory)

| operation | cmds before | cmds after | p50 before (µs) | p50 after (µs) | min before (µs) | min after (µs) |
|---|---:|---:|---:|---:|---:|---:|
| record (a new lesson) | 2 | 1 | 739 | 1038 | 397 | 670 |
| recall (one lesson) | 1 | 1 | 673 | 643 | 333 | 335 |
| retire | 2 | 1 | 1192 | 957 | 689 | 568 |

One command each (the lessons of an audience are one document, phase E). Latency: the record reads slower (0.40 to 0.67 ms min; one
update pipeline over a document of lessons against an insert of a small one), the retire faster, the recall equal. The price of having
no window is paid in the record, and it is the price the owner chose.

### Redis (memory)

| operation | round trips before | round trips after | p50 before (µs) | p50 after (µs) | min before (µs) | min after (µs) |
|---|---:|---:|---:|---:|---:|---:|
| record (a new lesson) | 7 | 1 | 551 | 50 | 401 | 35 |
| recall (one lesson) | 3 | 1 | 427 | 32 | 210 | 17 |
| retire | 7 | 1 | 534 | 56 | 118 | 28 |

A record, a retire and a recall are one client call each (the scripts), against 7, 7 and 3 round trips for the `WATCH`/`MULTI`/`EXEC`
loop and its connection per call. The latency falls by a factor of 9 to 13 at p50. A stored lesson takes about 550 to 600 bytes
(`used_memory` delta per record call, before: about 790), *unverified* across Redis versions.

### Where the numbers do not support the design

* SQLite `claim_due` and `push_claim_due` (above).
* MongoDB `journal_put` of a new entry and the memory's `record` (a pipeline with an upsert is dearer than an insert).
* The queue path (above).
* `gc_body` on PostgreSQL (a function call for a statement that finds nothing).

### Run in phase F

On PostgreSQL 18.7, MongoDB 8.0 and Redis 8.2 with `ADAM_TEST_REQUIRE_DB=1`, in podman (the servers of the owner; this sandbox has no
Docker): see the pull request for the exact results. The case `each_write_function_takes_the_weakest_lock_that_serialises_it` failed once in
a full run on a loaded machine (its `at` was older than the configuration's due time, so the push claim found nothing to lock); it
passes alone and now takes the time after the configuration exists. The pgmq SQL is `pgmq-extension/sql/pgmq.sql` of the tag `v1.13.2`,
sha256 `35917a3c…93bf`, *verified 2026-11-29*, installed into a separate database.

## Phase G: the four regressions of phase F (2026-11-29)

Phase F listed four operations that read slower than before the ADR. Each was measured in its own session on the same servers
(release build, PostgreSQL 18.7, MongoDB 8.0, SQLite bundled; `ADAM_B1_N` 500 or 300, three runs each, the machine shared, so read
**min**; a "before" is the code of phase F run in the same session as its "after"). Counts did not move: every operation is the
statement or command count of phase F.

| # | Operation | Phase F (min, µs) | Phase G (min, µs) | Verdict |
|---|---|---:|---:|---|
| 1 | SQLite `claim_due` | 90 (was 38 before the ADR) | 63 to 113 either way | **not fixed**, no variant is faster than the current index |
| 2 | PostgreSQL `gc_body` | 160 (was 94) | 101 to 115, against 274 to 344 for the phase F function in the same session | **fixed** |
| 3 | MongoDB new journal entry | 860 (was 570) | 632 to 721, against 757 to 824 in the same session | **improved by about 13 %**, not to 570 |
| 4 | MongoDB memory `record` | 670 (was 400) | unchanged | **not fixed**, the trade-off is documented below |

**1. SQLite `claim_due` (no change; schema stays 4).** The cost is not only the walk past leased rows. Measured on the harness's
own database with the real statement (Python `sqlite3` 3.53.1 on a copy of the harness file, 700 due runs of one agent, 600 claims in
a row, the min of each 100): the current index `(agent, sched_at, id)` goes 29, 35, 40, 47, 54, 60 µs as the leased rows pile up
(about 0.05 µs a leased row, a table lookup each). A covering due index `(agent, sched_at, id, lease_until, owner)` (the phase F
suggestion, schema 5 with a migration, the plan reads `COVERING INDEX`) goes 48, 55, 56, 58, 47, 50: flat but 19 µs dearer to
start, because every claim, renewal and release now rewrites an index entry; it breaks even near 400 leased rows. The Rust harness
agrees (claim min 76, 103, 90 µs against 103, 64, 80 for the old index in the same session; `renew_lease` 9 to 10 µs against
6 to 7). A split into one partial index of unleased rows and one of leased rows by `lease_until`, with the claim a `UNION ALL` of the two,
is flat at 82 µs and doubles `renew_lease` and `release_lease` (5 to 10 µs). The rest of the gap to the five-statement claim is
the statement itself: the same single `UPDATE .. RETURNING` without the `RETURNING` clause is 24 µs against 46 (`RETURNING` buffers
the rows it returns; `rowid IN` and `UPDATE .. FROM` forms measured the same). Phase F's own run walks 300 to 500 leased rows that are never released, which no worker
does (a process holds a lease per run in flight, and a start clears every lease), so at a realistic few
tens the covering index would only add its write cost. **Not built**; the claim stays one statement (a count of 1 against 3 before
the ADR) and 60 to 110 µs against 40 µs. The covering index and the split are the two things to try if a deployment ever holds
hundreds of leases: `tests/schema.rs` of that experiment checked `EXPLAIN QUERY PLAN` for `COVERING INDEX`; it was not kept.

**2. PostgreSQL `gc_body` (fixed, two causes).** (a) The lock: `SELECT .. FOR NO KEY UPDATE` writes the tuple's `xmax`, which assigns a
transaction id, writes WAL and flushes it at commit; a call that finds nothing became a write transaction (`pgbench` with
`-M prepared` against the harness's schema: the bare lock `SELECT` 0.33 to 1.37 ms, a plain `SELECT` 0.04 ms, the plain `DELETE` 0.07 ms,
the phase F function 0.64 to 1.34 ms). (b) A `LANGUAGE sql` function with a `BEGIN ATOMIC` body is planned again by every call; a
CTE body with a `FOR` clause and a data-modifying CTE costs 0.16 ms of planning alone (`EXPLAIN (ANALYZE)`: planning 0.87 ms on a cold call, execution 0.016 ms;
the same statement as a `LANGUAGE sql` function without the lock CTE, 0.13 to 0.18 ms). The fix is a PL/pgSQL function (plans are cached for the session, `SET search_path FROM CURRENT` like
the other PL/pgSQL functions): it first asks whether a generation other than the kept one, older than the cutoff, exists (no lock, no
write), returns 0 if not, otherwise locks the run row `FOR NO KEY UPDATE` and deletes. `pgbench`: 0.09 ms against 0.07 for the bare `DELETE`
and 0.64 to 1.19 ms for phase F's function. Harness (3 runs each, same session): **101, 101, 115 µs min, 110 to 138 p50** against **274, 327, 344 min,
487 to 646 p50** for the phase F function, with the read floor (`body_list`) at 130 to 155 µs that session.
**The lock review's guarantee:** a write to a run still takes the run row first and waits for a transaction that holds it
(`gc_body_waits_for_the_run_row_lock` now seeds a collectable generation, holds the row, and requires the call to wait, then to delete 1).
What changed is that a call with nothing to delete takes no lock, because it writes nothing and so has no order to keep; it cannot delete
a row it did not see, and every generation a concurrent commit supersedes was written before its commit. The new case
`gc_body_with_nothing_to_delete_does_not_take_the_run_row_lock` holds the row and requires the call to return 0 within 5 s.
Mutations: the lock `FOR NO KEY UPDATE` removed fails `gc_body_waits_for_the_run_row_lock`; the nothing-to-delete check disabled fails
`gc_body_with_nothing_to_delete_does_not_take_the_run_row_lock`. Schema version 13 is unreleased (main is 11), so the function and the
`schema-v13.sql` fixture are edited in place. Run: the whole `adam-store-postgres` suite with `--features memory`
against 18.7. *Not changed, to verify:* the other `BEGIN ATOMIC` functions are planned by every call too; their cost was within the noise of
phase F and they were left alone.

**3. MongoDB new journal entry (improved).** The upsert is now `$setOnInsert` with the same fields and the same `ReturnDocument::Before`,
not an update pipeline with a `$cond` per field. In the scratch measurement on one server (new `_id` per call, 400 calls, three
rounds): the pipeline upsert 0.41 to 0.58 ms min, `$setOnInsert` 0.17 to 0.19, `insert_one` 0.13. The harness (`journal_put`, a new entry):
**632, 692, 721 µs min, 740 to 1202 p50** against **757, 797, 824 min, 980 to 1058 p50** for the pipeline in the same session; the
replay and the non-determinism cases are untouched (1 command). The second command, the check that the run lives, stays: it is
the order phase D proved (the purge tombstones before it deletes, so the check follows the write), and a find on `_id` with a
projection is already covered by the `_id` index (`load_run` is 86 to 142 µs min in the same session, the floor of the extra command).
Reading the tombstone from the upsert's response is not possible, since the upsert touches the journal collection, not the run. The
gap to the 0.57 ms of the insert-first code is the upsert against the insert; insert-first would put the replay back at two commands
(an insert, a duplicate key, a `find`), which is the count phase F removed. Mutation: `$setOnInsert` replaced by `$set` (a replay overwrites)
fails `journal_first_writer_wins` and `journal_concurrent_writers_agree` of the conformance suite (the only two). Run: the crate's suites with `memory` (unit 30, conformance 90, memory 22).

**4. MongoDB memory `record` (not fixed; the trade-off).** The scratch measurement (new audience per call, one server, 400 calls, three
rounds): `insert_one` of the document 0.13 ms min, a `$setOnInsert` upsert 0.17 to 0.19, a pipeline upsert with one trivial `$set`
0.20 to 0.21, **the record's pipeline 0.34 to 0.58**. The cost is the expression, not the machinery: 0.2 ms of evaluation over a document
that has no lessons. Two rewrites, both with the same results on a populated audience (a record into a full one refused, a root cause that serves
replaced, the oldest retired lesson evicted, checked against each other) were no cheaper: one `$replaceWith` stage with `$let` (0.41 to 0.55) and one that computes the root cause's
index once with `$indexOfArray` instead of three `$filter`s (0.40 to 0.41 against 0.34 to 0.41, and 0.74 to 0.79 against 0.72 to 0.77 ms min for a record into
an audience of 50 lessons). The pipeline stays as phase E built it. Anything cheaper decides in the client or in two commands, which reopens
the window the owner closed (sixteen writers must stay within the limit): **the record costs about 0.3 ms more than the insert it replaced, and that
is the price of the limit without a window.** A `record` is a human-approved lesson (a few a day), not a step of a run.

Not done and why: the SQLite claim (1), a record at the insert's price (4), the new journal entry at the insert-first price (3: a
duplicate-key replay would be two commands again). The people page's table is unchanged except for the sentence on what is dearer.

## Note (2026-11-29): a refused commit changes nothing, in SQLite and MongoDB

The reference-model properties of ADR 0095 (T1) found two commits that broke decision 2 of the people page ("a refused write
changes nothing"). The SQLite commit wrote its blob references before the compare-and-set (now after, in the same
transaction), and the MongoDB commit left its rows and references behind when the duplicate `open_key` refused it
(`ConversationBusy`; now the cleanup of a lost compare-and-set runs there too, and removes only the references the commit
inserted). The "one server operation where the backend allows" design is unchanged: no round trip was added to a commit that
succeeds. See [the fix](0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md#fix-2026-11-29-the-refused-commits).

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
| `MongoMemory` | `crates/adam-store-mongodb/src/memory.rs:128`–`:210` | **load all, decide in Rust, then `replace_one` or `insert_one`: not atomic** | **built** (phase D): an audience document with slots, [above](#m1-for-mongodb-the-audience-limit-cratesadam-store-mongodbsrcmemoryrs) |
| `RedisMemory` | above | WATCH loop | **built** (phase D): two scripts |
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
| A procedure that `COMMIT`s only from a top-level `CALL`; through the extended protocol of `tokio-postgres` | *verified 2026-11-27* (the first), *verified 2026-11-29 on PostgreSQL 16.15* (the second: works outside a transaction, `2D000` inside one) | 0082's page; `tests/purge.rs` |

## Slice proofs (the new ones)

| Slice | Decisive cases | Broken on purpose |
|---|---|---|
| R1 | the existing read cases (`body_*`, listing, `activity`, `open_run_for_conversation`); a new `one_statement_per_operation` counting test; `every_function_is_created_and_answers` | a read function that ignores `served`; a count of 2 |
| K1 | new `commit_retry_after_a_lost_acknowledgement_lands_once`, `commit_different_write_same_version_conflicts`; `concurrent_commits_single_winner` | the key compare removed; the key compared but not stored |
| L1 | `claim_is_exclusive_under_concurrency`, `concurrent_commits_single_winner`, `conversation_race_single_winner`, a `pg_locks` case per function | the lock removed from `commit_run`; `SKIP LOCKED` removed from a claim |
| M1 (PostgreSQL phase B, MongoDB and Redis phase D) | `memory_conformance!`, a 16-writers-one-audience case for each adapter | the limit check after the write; (Mongo) the load and replace form must fail the new case before it is replaced |
| Q1 | `store_conformance!` with `queue`, the concurrency suite, a stalled-consumer redelivery case | the result row not written; two consumers without the version compare |
| L2 (built, phase C) | the SQLite suite; `every_statement_is_prepared_through_the_cache`; `statements_per_operation_stay_within_the_budget` | the `format!` of a statement moved back into a call (the source count fails) |
| G1 (built, phase D) | the Mongo suite; `round_trip_tests` per operation | the journal's fill-if-absent, the run checks, the activity's lease test, the pinned owner removed (table above) |
| D1 (built, phase D) | `memory_conformance!` on Redis; 16 writers; the script cache flushed | the limit check removed; the creation time dropped |
| B1 | the recorded table | — |

## The stronger tests (not this ADR)

ADR 0095, written after this pull request merges, decides: property tests against the in-memory reference
(`adam-store-testkit`), the concurrency suite, fault injection (a killed connection, a stalled consumer, a lost
acknowledgement), performance budgets from B1's numbers, and the branches they run on (`main` and `fix/tests/*`). It checks the
invariants of decision 2 of the people page.
