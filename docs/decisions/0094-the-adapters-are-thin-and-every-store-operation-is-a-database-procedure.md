# 0094. The adapters are thin: every store operation is a database procedure, and writes are serialized in the database

Status: **Accepted** (2026-11-29). It **amends [0082](0082-the-sql-adapters-keep-their-rules-in-the-database.md) decision 1**
(0082's decisions otherwise stand) and extends its scope from the SQL adapters to every adapter. The owner decided on
2026-11-29:

> *"We need to redo all tests but stronger. And for that, we need somewhat optimisation first: less operation shall stay in code; Postgres can do procedures, queues… I guess mongo too, I'm not sure for SQLite, but it's so tiny that it shouldn't matter if there's only a single pooled connection. I want the adapters to be improved and speeded up before we renew all tests. I want the adapter layers, project wide, as thin as possible"*
>
> *"Finish 0082 in one PR, then extend it in the same PR, then merge it. Store operations, read included, are optimised database procedures in their respective adapters"*
>
> *"I was thinking about queuing write operations to avoid errors or ordering. I come from financial sector and we need to ensure no missing or wrong information due to race conditions right ? So if pgmq, why not, but here it's just a writing queue I'm talking about"*
>
> *"pgmq or not: I think we can do both; we write one adapter having pure sql, another one with pgmq. Cool because the built-in is the one without, a feature flag enables the pgmq. Then we lock in the first alternative by row locks, version, ownership and voila"*

The survey (every operation of every adapter, with its code), the facts and their sources, and the gates are the agent
page: [0094, the evidence](../../.agents/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md).

## Context

0082 moved the rules that need several statements into PostgreSQL and left the reads, the lease calls, the create and
the blob calls as inline statements, because one statement is already atomic and a function would cost a migration. The
owner now wants more: the adapter's Rust is to hold no logic, the database does the work in one round trip, and a
write must never be lost or applied twice. The stronger tests come after, so the adapters are made fast and thin first.

Two things stand in the way. MongoDB and Redis have no stored procedures in PostgreSQL's sense, and the MongoDB store is
built for a standalone `mongod`, which has no multi-document transaction. Those limits shape decision 4.

## Decision

1. **PostgreSQL: every store operation, reads included, is one function call.** This amends 0082 decision 1, which kept
   reads, creates and lease calls inline. Which kind of function:
   - **`LANGUAGE sql`, `BEGIN ATOMIC` or `RETURN`**, for an operation that is plain SQL: reads (`STABLE`, so the
     planner may treat them as reads), the create, the lease calls, claims, listings, put/list/delete of a push
     configuration, blob put and get, a purge batch. The body is parsed when the function is created, so a renamed
     column fails the migration, not a request.
   - **PL/pgSQL, `VOLATILE`**, only where it needs control flow, a `RAISE`, or a **fresh snapshot between two
     statements**: a commit with a head and a body, the journal append, the push commit. A `VOLATILE` function takes a
     fresh snapshot for each query it runs, which is what reports the winning version of a lost race.
   - Kept from 0082: `SECURITY INVOKER`; `SET search_path FROM CURRENT` on PL/pgSQL; names carry the table prefix; a
     migration under the advisory lock; a changed function bumps the schema version, a changed contract takes a new
     name; the caller's clock is an argument; a lost race is an outcome, a refusal is a classed `RAISE` (`AD001`–`AD004`,
     more as needed).
   - **What 0082 held against functions for reads, and the answer.** *`EXPLAIN` visibility:* `pg_stat_statements` with
     `track = all` and `auto_explain.log_nested_statements` show the statements inside a function; the deployment
     enables them, and the chart documents it. *Plan caching:* a call is one prepared `SELECT * FROM fn($1…)`, prepared
     once per connection as today; the plans inside a function are cached by the server. *A migration per change:*
     accepted, it is the price of the owner's decision; every function lives in one list that a migration re-creates
     whole when a column under it changes. Whether the planner inlines a simple `LANGUAGE sql` function into the
     calling query is *unverified*, and nothing here depends on it.
   - A procedure (`CALL`) is used only where an operation must commit inside itself (a sweep's batch loop), and only
     after a test shows it works through the driver; until then that loop stays in Rust (0082 decision 6).
2. **Writes are serialized in the database, the built-in way.** No queue, no lock outside PostgreSQL:
   - **Row locks.** A write to a run locks its row (`FOR NO KEY UPDATE`, or `FOR UPDATE` where a key column changes)
     inside the function; claims use `SKIP LOCKED`. The lock order is always the run row first, then its children.
   - **The version compare-and-swap.** A commit names the version it read; a different version is refused with
     `Conflict` and the version that won.
   - **Ownership.** A lease belongs to one worker: renewal and release name it, and a pinned run goes to its owner only.
   - **Idempotency keys.** A write carries a key, so a retry of a write that landed returns the recorded result and does
     not apply again. Most writes already have a natural key (the run id, the journal `(run, seq)`, a blob's digest, a
     push `(run, id)`, a lesson's root cause); the commit gets an explicit one (decision 5).
   - **A conflicting write is refused with a classed error** (`Conflict`, class `Conflict`); it is never merged and
     never dropped.

   The invariants, written as properties the stronger test suite will check: **no lost write** (an acknowledged commit is
   in the store after any later sequence of operations); **no double apply** (a retried write changes the store once);
   **a defined order per run** (versions form 1, 2, 3 without a gap; two commits never share a version); **one open run
   per conversation**; **one owner per lease**; **a refused write changes nothing**.
3. **A second PostgreSQL write path over pgmq, behind a feature flag, off by default.**
   - **Where.** The feature `pgmq` of `adam-store-postgres`, not a new crate: it shares the schema, the functions and
     the migration, and a second crate would copy them. The built-in path (decisions 1 and 2) is the default and the
     reference; the flag only adds a path and a setting (`ADAM_STORE_WRITE_PATH=direct|queue`, `direct` by default).
   - **What the queue serializes.** Writes only, never reads. A write is a message `{operation, arguments, write key}` on
     one of N queues chosen by a hash of the run id (the aggregate), so one run's writes are in one queue, in arrival order.
   - **Who consumes.** One consumer task per queue, in each store process, taking one message at a time, applying it by
     calling **the same function of decision 1**, writing the outcome into a results table, and archiving the message,
     all in one transaction. The queue never replaces the rules: the function still takes the row lock and compares the
     version, so a second consumer, a redelivery or a process that bypasses the queue cannot break order or apply twice.
   - **How the caller learns the outcome.** `Store` is request and answer, so the call enqueues and then waits for its
     result row (a poll, with `LISTEN`/`NOTIFY` only to wake it sooner, Rule 5), and returns exactly what the direct path
     would. A wait that times out is an ambiguous outcome: the caller retries with the same write key and receives the
     recorded result.
   - **Why this is not where order is lost.** pgmq documents "exactly once" only *within a visibility timeout*, so a
     consumer that stalls past it is redelivered; the write key and the row rules make the second application a no-op.
   - **Deployment.** pgmq installs as an extension or, by its README, as plain SQL on an existing instance (*verified
     2026-11-29*); whether the extension route needs a shared library was *unverified*, and is verified in phase E below (it does). The deployment installs it; the
     store refuses to start in `queue` mode without it (fail closed, Rule 4).
   - **Proof.** It passes the same `store_conformance!` and the concurrency suite as the direct path, and ships only if
     its measured cost is justified; the owner decides after the numbers.
4. **The other adapters follow the principle as far as the backend allows.** In every adapter the Rust layer builds the
   parameters, makes the call, and maps rows and error codes to classed errors, and does nothing else.
   - **SQLite.** No procedures. The logic is in constraints, views and triggers (0082 decision 8, finished here); every
     statement is prepared once (`prepare_cached`, as the PostgreSQL adapter does). The one connection behind a lock is
     kept: one process, one writer, so there is nothing to serialize beyond it.
   - **MongoDB.** No stored procedures (*unverified*, and server-side JavaScript is not used). Thin means **one server
     operation per store operation**: `findOneAndUpdate` with an update pipeline, `updateMany`, `bulkWrite`, an
     aggregation. The standalone `mongod` stays supported, so no multi-document transaction: a commit with a body keeps
     its compensation (today's design), and moving it into a transaction is a question for the owner, since it would
     require a replica set.
   - **Redis** (`adam-memory-redis`). Lua scripts (`EVALSHA`, loaded once) replace the `WATCH`/`MULTI`/`EXEC` retry
     loop: one atomic call, no retry, no connection per call. `FUNCTION` (Redis 7) is not adopted, to keep older servers
     and Valkey working (*unverified*).
   - **Memory and Evidence** (`PgMemory`, `MongoMemory`, `RedisMemory`, and the Evidence adapters when built) follow the
     rule of their backend: PostgreSQL functions (`record`, `recall`, `retire`, `submit`, `gather`), a pipeline update, a
     script. The audience limit is checked inside the one operation.
5. **Order and scope: one pull request, then the stronger tests.**
   - **(a) Finish 0082:** P3 (`sched_at`, the headless commit), P4 (journal), P5 (commit with head, body and blob
     references), P6 (push claim and commit), P7 (purge, blob sweep, body collection), S1 and S2 (SQLite).
   - **(b) Extend, same pull request:** reads and the remaining inline statements as functions (R1); the commit's write
     key (K1, an additive field of `RunUpdate`, announced as a break for implementers); memory functions (M1); the
     direct-path invariants in the database (the row-lock and ownership review, L1); the pgmq path (Q1); SQLite prepared
     once (L2); MongoDB one-operation-each (G1); Redis scripts (D1); the measurement (B1). Evidence adapters join when
     they exist.
   - **(c) The stronger tests come after and are their own ADR (0095)**: property tests against the in-memory
     reference, concurrency, fault injection, and performance budgets, run on `main` and `fix/tests/*` only. This ADR
     fixes only the invariants they check (decision 2).
   - **"Speeded up" is measured** by statements (round trips) per operation and latency per operation (p50, p99), on one
     fixed database, before at `9ad5b053` and after, recorded in the pull request and the agent page. A count that rises
     is a finding, not a pass.

```mermaid
flowchart LR
    C["Caller: Store trait"] --> A["Adapter (Rust): bind, call, map errors"]
    A -->|direct, default| F["One database function"]
    A -->|"queue (feature pgmq)"| Q["pgmq queue per run hash"]
    Q --> K["Consumer: same function"]
    K --> F
    F --> R["Row lock + version + owner + write key"]
    R --> T[("Tables")]
```

## Slices

| Slice | What | Status (2026-11-29) | What is left |
|---|---|---|---|
| P3 to P7, S1, S2 | 0082's unbuilt slices | **built** (PostgreSQL schema 13, SQLite schema 4) | nothing |
| R1 | every read, create, lease call, push and blob call as a function | **built** | nothing |
| K1 | the commit's write key and the recorded result | **built** in the three stores | an additive field of `RunUpdate`: implementers must store it |
| L1 | the lock and ownership review of every function | **built** | nothing |
| M1 | memory as functions, pipelines, scripts | **built** for PostgreSQL, MongoDB and Redis | the Evidence adapters, when they exist |
| Q1 | the pgmq path | **built for the commit and the journal append only**, off by default | the other writes stay direct; no `LISTEN`/`NOTIFY` between processes; archive pruning is an operator job; the chart does not render `ADAM_STORE_WRITE_PATH`; ships only if the owner accepts its cost (below) |
| L2, G1, D1 | SQLite prepared once; MongoDB one operation each; Redis scripts | **built** | MongoDB's journal append and push put stay at two operations (write, then check the run lives); no MongoDB transaction |
| B1 | before and after | **built**, final numbers below | `ADAM_B1_ASSERT` is a manual gate: CI's PostgreSQL has no `pg_stat_statements` |

### The final measurement

Measured on 2026-11-29 on PostgreSQL 18.7, MongoDB 8.0 and Redis 8.2, in release builds, before this ADR (`9ad5b053`) and after phase E. Round trips are what the
server is asked per call; times are the fastest call (min), because the machine was shared. The full tables, with the method, are on the
[agent page](../../.agents/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md#phase-f-the-final-b1-before-adr-0094-and-after-phase-e-2026-11-29).

| Operation | Before | After |
|---|---|---|
| PostgreSQL commit with a head and a body | 7 statements, 1.08 ms | 1 statement, 0.70 ms |
| PostgreSQL commit with a head | 4 statements, 0.61 ms | 1 statement, 0.34 ms |
| PostgreSQL commit, stale version or missing run | 2 statements | 1 statement |
| PostgreSQL journal replay | 2 statements | 1 statement |
| every other PostgreSQL operation | 1 statement | 1 statement |
| SQLite create, headless commit, claim | 5 statements each | 1 statement each |
| SQLite lease call, journal append | 3 statements | 1 statement |
| SQLite first body | 15 statements | 5 statements |
| MongoDB claim | 3 commands, 1.6 ms | 1 command, 0.59 ms |
| MongoDB journal replay, activity | 2 commands | 1 command |
| MongoDB memory record, retire | 2 commands | 1 command |
| Redis memory record, retire | 7 round trips, 0.40 ms | 1 round trip, 0.03 ms |
| Redis memory recall | 3 round trips | 1 round trip |

Not everything got faster. The SQLite claim is one statement instead of five but takes longer (0.06 to 0.11 ms against 0.04 ms: the
single `UPDATE .. RETURNING` costs more, and it walks leased rows in the due index; an index that avoids the walk costs as much in writes as it saves), a new MongoDB journal entry
costs a little more (0.63 to 0.72 ms against 0.57: an upsert instead of an insert, so that a replay is one command) and the MongoDB memory's record
costs 0.67 ms against 0.40 (an update pipeline decides the audience's limit in one atomic step, which is the price of having no window), and
**the pgmq path costs about 4 to 6 ms more per commit or journal append than the direct path (a headless commit: 0.6 ms to 5.1 ms median,
1.6 ms to 8.5 ms p99)**. That last number is what the owner decides on: the queue is off by default and the shipped image does not build it.

*Built 2026-11-29 (phase A):* P3, P4, P5 and K1, and the B1 harness with its first numbers; the proofs and the measurements are on the [agent page](../../.agents/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md#b1-measurements). 

*Built 2026-11-29 (phase B, PostgreSQL, schema version 13):* P6, P7, R1, L1 and M1, and the B1 numbers after them: every PostgreSQL store operation and `PgMemory`'s three calls are one function call, a commit sends only the rows after the run's known length, and each lock has a case that fails without it. Q1 (pgmq) follows.

*Built 2026-11-29 (phase D, MongoDB and Redis):* G1, D1 and M1 for the two. A MongoDB claim is one `findAndModify` per run, a journal append or a push put is one upsert and the check that its run lives (never a transaction), the activity is one aggregation; the audience limit lives in one document per audience, taken before the lesson is written, and holds under sixteen writers. Redis `record` and `retire` are one Lua script call each on one shared connection. The SQLite claim reads one agent as `agent = ?` and drops the empty busy list. See the [agent page](../../.agents/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md#phase-d-mongodb-and-redis-built-2026-11-29).

*Built 2026-11-29 (phase C, SQLite, schema version 4):* S1, S2 and L2: the served document is a view, the rules are triggers (`sched_at`, the version step, the journal's determinism, the body slot, the collection of superseded generations, the blob digest), a claim and a purge are one statement, and every statement is prepared once. A headless commit, a create, a claim, a lease call and a journal append are one statement; a commit with a body is five. The plan of a body write (which generation, from which row) stays Rust, as the survey said.

## Consequences

- **The adapters shrink to bind, call, map.** A reader finds every rule in the schema, an operator reads a function.
- **Fewer round trips**, which is what a transaction-mode pooler (0092) wants: one call is one statement.
- **Migrations get heavier.** More functions depend on more columns; the re-created list is the price.
- **A new required piece for the queue path** (pgmq), only for those who turn it on.
- **A break for implementers of `RunUpdate`** when K1 adds a field; the PR and the READMEs say so.
- **MongoDB stays thinner than PostgreSQL** by design: it keeps no transaction.
- **The numbers are unknown until B1**; the cost of a call is *unverified* (0082 said the same).

## Alternatives rejected

- **Reads stay inline (0082).** Rejected by the owner's decision of 2026-11-29.
- **Procedures for everything.** A procedure cannot be selected from and returns at most one row.
- **A queue only, no row locks.** A queue gives an order of arrival, not safety: redelivery, a second consumer and a
  writer outside the queue break it. The row rules are the lock; the queue is an option on top.
- **A queue instead of the built-in path.** The owner chose both, with the built-in as default.
- **Multi-document transactions for MongoDB now.** They need a replica set; the standalone `mongod` stops working.
- **`FUNCTION` for Redis.** It needs Redis 7 and loading on every failover.
- **The database's clock.** Unchanged from 0082.

*Built 2026-11-29 (phase E, MongoDB memory and the pgmq path):* the owner asked for no assumption about time under races, so the MongoDB memory no longer has a second collection or a grace period: the lessons of an audience are **one document**, and `record`, `recall` and `retire` are each one atomic single-document operation (the limit and the upsert by root cause are decided in one update pipeline). Q1 is built as the smallest complete slice: `ADAM_STORE_WRITE_PATH=queue` (feature `pgmq`, off by default, refused at start without the feature or without pgmq in the database) sends **the commit and the journal append** through pgmq queues, a consumer applies each message in one transaction by calling the same function and records the answer, and the same conformance suite passes through it. The other writes stay direct. *Amended 2026-11-29:* decision 3's "whether the extension route needs a shared library is *unverified*" is **verified 2026-11-29** (pgmq 1.13.2's `pgmq.control`: `module_pathname = '$libdir/pgmq'`, so yes; the plain-SQL route needs none), and the consumer reads its message inside the apply transaction, so a consumer that dies leaves the message visible at once; the visibility timeout is the backstop for a consumer that commits its read and stalls. See the [agent page](../../.agents/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md#phase-e-mongodb-memory-in-one-document-and-the-pgmq-path-2026-11-29).

*Built 2026-11-29 (phase F, the close):* the final B1 on PostgreSQL 18.7 (the table under *Slices*), the slice table above with what is left of each slice, and the READMEs of the touched crates. What is left is the owner's: whether Q1 ships (decision 3 says only if its cost is justified; the numbers are above), whether the chart renders `ADAM_STORE_WRITE_PATH`, and who prunes pgmq's archive tables. The facts about pgmq (its API, its `exactly once within a visibility timeout`) are *verified 2026-11-29* on the agent page; the behaviour under a transaction-mode pooler stays *unverified*.
