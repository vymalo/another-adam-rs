# What limits the PostgreSQL store

Part of [store adapters](../store-adapters.md). Measured on 2026-12-24 with the
[store load test](../../how-to/testing/store-load.md), at commit `e0a0a2c`.

Three limits show, in this order as the number of open runs grows:

| | What gives way | At | What happens | What moves it |
|---|---|---|---|---|
| 1 | The worker slots | 4 runs per replica (`WORKERS`, default 4) | runs wait; the database is almost idle | a higher `WORKERS`, more replicas |
| 2 | The server's connections | above 5 replicas at the default pool of 16 and PostgreSQL's default of 100 connections, once the pools fill | **runs fail** | a smaller pool, PgBouncer, a higher `max_connections` |
| 3 | The server's CPU | about 250 model calls a second begin to fill one core; the most seen is 480 | runs slow down, none fail | more cores |

The disk is not on the list. A commit that waits 3 ms for the disk, or none at all, changes the throughput by no more
than two equal runs differ.

**These are the numbers of a small cloud machine.** They show the order of the limits, not what a production server
carries.

## From model calls to open runs

The database sees model calls, not runs. A run whose model answers in 10 s makes 0.1 calls a second.
So 250 calls a second are about 2,500 runs that work at the same time. The test uses 2 s, which makes 500 runs.

A model call costs the store about five writes: two journal entries, a commit, a claim and a release. A run that
streams its text also sends up to ten live pieces a second through `pg_notify`.

```mermaid
sequenceDiagram
    participant W as Worker
    participant P as Pool (16 per replica)
    participant S as PostgreSQL
    participant M as Model
    W->>P: ask for a connection, for each call to the store
    P-->>W: a free one, or wait up to 30 s
    W->>S: claim_due
    W->>M: ask (no connection is held)
    M-->>W: answer
    W->>S: journal_put (the answer)
    W->>S: journal_put (the tool's result)
    W->>S: commit_run
    W->>S: release_lease
    S--xP: "too many clients" when a new connection is one too many
```

```mermaid
stateDiagram-v2
    [*] --> Waiting: the run is due
    Waiting --> Stepping: a worker slot is free (limit 1)
    Stepping --> Waiting: committed, the next model call
    Stepping --> Retrying: connection refused (limit 2)
    Retrying --> Waiting: after a backoff
    Retrying --> Failed: 5 attempts used
    Stepping --> Done: the last answer
    Done --> [*]
    Failed --> [*]
```

## The server's CPU

2 replicas with 4,096 workers each, so slots limit nothing. A run is 5 model calls of 2 s with 4 KB tool answers.
"Added" is the time a run takes beyond its model calls, for each call.

| Server cores | Runs open | Model calls/s | Of ideal | Added, median | Added, p95 | Cores used |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 256 | 126 | 99% | 11 ms | 15 ms | 0.59 |
| 1 | 512 | 252 | 98% | 28 ms | 36 ms | 0.95 |
| 1 | 1,024 | 434 | 85% | 384 ms | 505 ms | 1.00 |
| 1 | 1,536 | 480 | 63% | 1,145 ms | 1,610 ms | 0.99 |
| 2 | 512 | 254 | 99% | 13 ms | 17 ms | 1.40 |
| 2 | 1,024 | 498 | 97% | 46 ms | 64 ms | 1.82 |
| 2 | 1,536 | 682 | 89% | 236 ms | 319 ms | 1.70 |

With 2 cores the test itself used 1.6 of the 2 cores left to it, so 682 is a lower bound.

## One setting at a time

One server core and 1,024 open runs, unless the row says otherwise. Equal runs differed by up to about 75 calls a second at
this load.

| Changed | Model calls/s | Added, median | Failed runs in 12 s |
|---|---:|---:|---:|
| nothing | 434 | 384 ms | 0 |
| `synchronous_commit = off` | 459 | 173 ms | 0 |
| 3 ms more for each flush (`commit_delay`) | 428 | 384 ms | 0 |
| live events stay in the process (`NOTIFY_LOCAL_ONLY`) | 404 | 450 ms | 0 |
| 5 replicas, pool of 16 | 374 | 719 ms | 0 |
| 7 replicas, pool of 16 | 203 | 209 ms | **83** |
| 7 replicas, pool of 8 | 347 | 844 ms | 0 |
| 256 runs of 40 calls of 1 s, 1 KB answers | 251 | 44 ms | 0 |
| 256 runs of 40 calls of 1 s, 16 KB answers | 229 | 191 ms | 0 |

- **Connections.** A replica opens up to its pool plus one for the notification listener. 7 × 17 is 119, over the
  server's 100. PostgreSQL refuses the rest, the step is retried, and after 5 attempts the run fails.
- **Long conversations** cost more: a claim reads the whole transcript. With 16 KB answers a call writes about 39 KB of
  WAL, against 8 KB with 1 KB answers.

## Not measured

- A server on another machine: each call then also waits for the network.
- A database with many finished runs, and the retention sweep.
- PgBouncer under this load. The store is tested [behind it](../../../crates/adam-store-postgres/docs/tests.md).
- PostgreSQL settings other than the ones named: the server ran with its defaults.
- MongoDB and SQLite.
