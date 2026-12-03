# Store adapters

The `Store` port ([`adam-core`](../../crates/adam-core/README.md)) is the durable state: runs, journal,
leases, A2A push-notification configs and their delivery progress, a run's file bytes (blobs), a run's
transcript (body), and the listing of a caller's runs. Two adapters ship, and every adapter must pass
the same conformance suite ([`adam-store-testkit`](../../crates/adam-store-testkit/README.md)). The
PostgreSQL one runs on `tokio-postgres`, pooled by `deadpool-postgres`, with `rustls` on `aws-lc-rs`;
`sqlx` left the workspace with
[ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)
decision 1, and the schema and statements did not change. The model they implement is in
[Architecture](../architecture/01-introduction-and-goals.md#the-mental-model); the schema is in
[Data: the run store](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#data-the-run-store).

## Using a store

```rust
use std::sync::Arc;
use adam_core::{DynStore, NewRun, RunStatus, RunUpdate};
use serde_json::json;

// Pick one. Both take your existing pool/database handle too.
let store: DynStore = Arc::new(adam_store_postgres::PgStore::connect(&pg_url).await?);
let store: DynStore = Arc::new(adam_store_mongodb::MongoStore::connect(&mongo_uri, "myapp").await?);

store.migrate().await?; // idempotent, safe to run from every replica at boot

let run = store.create_run(NewRun::new("support-bot", json!({"turn": 0})).conversation("chat-42")).await?;
let run = store.commit_run(run.id, run.version, RunUpdate::new(RunStatus::Parked, json!({"turn": 1}))).await?;
```

A `create_run` or a `commit_run` returns the record **without its state** (`RunRecord::state` is `null`):
the caller has the state it wrote, and echoing it back would transfer the largest member of the record
on every transition. Read the run for its document (a store may have replaced a NUL in it);
`journal_put` is the exception and returns the entry it stored — its payload, because the loop decodes
the step's outcome from it, and its `signature`, because the runtime checks the entry it reads back
(ADR 0068).

**Every read that returns a record answers the same document** (ADR 0055, the contract release):
`load_run`, `load_head`, `claim_due`, `open_run_for_conversation` and `list_runs` serve the v5 **head**
when the store has a current one (`head_version == version`), and the whole `state` otherwise — a v4
run, or a head a **v4** commit did not rebuild (a tombstoned run, `state = null`, serves its head:
it is the only readable document). `state` is the tombstone (`null`) for a run whose head
is current, so the head is the run. A store that keeps no bodies (`keeps_bodies() == false`, the
default) is not written the contract: the runtime keeps the whole v4 `state` for it, and its reads
answer that, exactly as before.

`run_header` answers a run **without its state** — its id, agent, conversation, parent, status, wake
time, version, timestamps and lease — which is all a reader that only needs the run's own bookkeeping
(a cancel watch, a parent check) reads. The trait defaults it to `lease_until` + `load_run`; both
adapters override it with one projected read that never touches the state, and the conformance case
`run_header_matches_the_record` proves an implementation agrees with the two reads.

`PgStore::connect` builds a pool of 16 (the host sets it with `ADAM_DATABASE_POOL_MAX_CONNECTIONS`, 2 to 65535, per process;
one is refused because it serializes every store call, and a migration holds its connection); 
`connect_with_pool_size` takes the size explicitly, `from_config` takes an already parsed
[`adam-postgres`](../../crates/adam-postgres/README.md) `PgConfig` (what `adam-service` does, so
`DATABASE_URL` is parsed once for the store and the notification listener), and `from_pool` uses the
`deadpool_postgres::Pool` you pass. A value that is not an integer in range fails the connect rather
than falling back to 16. TLS comes from `DATABASE_URL` (`sslmode`, `sslrootcert`, `sslcert`,
`sslkey`); there are no Cargo features for it any more.

`keeps_blobs` / `blob_stored` / `put_blob` / `get_blob` / `purge_blobs` keep a file artifact's bytes
**out of the run's state**, content-addressed by `BlobId` (their SHA-256, 64 lower-case hex; the digest is
computed in `adam-runtime`, which has the hash dependency). A commit names the digests it **adds**
(`RunUpdate.blobs`, a delta the store unions; a commit that names none keeps the earlier ones), and
`purge_finished` deletes a blob once no surviving run references it and it is older than the cutoff;
`purge_blobs(before)` is the same sweep on its own. `blob_stored(id)` is one indexed existence
check: the runtime checks it before it re-sends a file's bytes, so a file an earlier commit uploaded
is uploaded once. A store that keeps no blobs leaves the bytes in the state, exactly as before. **A hand-built `RunUpdate { .. }` literal stops compiling** when it
gains the field: add `blobs: Vec::new()` or use `RunUpdate::new`.

`keeps_bodies` / `body_list` / `gc_body` keep a run's **transcript** beside its head (ADR 0055). The
contract release writes the head, the append-only body generation and the tombstone on every commit
of a v5 run **except a refused-split demotion** (which writes the whole v4 state and no head, so the
transcript is never put back in a head); the step path joins the head with the rows its claim read,
and `deliver`, `cancel_run` and `park_again` write the head they read, so it stays current. A generation is
`(run, generation, idx)`; `RunUpdate.body` is `{generation, rows, writer}`, where `generation: None`
appends the rows after the head's `len` and `Some(new)` is a compaction. A duplicate slot is this
attempt's retry when the row's `writer` is this attempt. A row another attempt wrote is adopted when
its message is the one this attempt would write; foreign rows older than the orphan grace (5 minutes,
far longer than the insert→CAS gap of a live attempt — milliseconds; the default lease is 30 s) are
collected and the insert retried once; a live attempt with a different message is a `Conflict`. The
delta win holds across every commit of a v5 run: a failed transition writes the head it read and no
rows, and the next split appends. A commit with `head: None` leaves the stored head and its
`head_version` alone — the runtime passes the head for a delivery, a cancel and a park, so `None` is
only a v4 commit (a process of the expand release) or a refused-split demotion (which writes the
whole v4 state and no head). `gc_body` never collects the generation the run's head names, whatever `keep` it is given, so a head
never names rows that are gone (PostgreSQL schema version 14). `load_head` is the observer's read
(`Runtime::view`). MongoDB answers it with one **projected** `find_one` that carries the head and the
record's own fields, never `state`; PostgreSQL with one `SELECT` of the `served` column, a virtual
generated column of the runs table (schema version 8, ADR 0082) whose expression is
`CASE WHEN jsonb_typeof(head) = 'object' AND (head_version = version OR state = 'null'::jsonb)
THEN head ELSE state END` (a JSONB `null` is not a head, and a tombstoned run serves its head). A
current head transfers only the head, and a v4 state the run still carries (a transcript, file
bytes) is not read. A stale or absent head serves the state — the `state` bytes are read only there.
That is the path of a run before its first split, of an agent whose `split` returns `None` (it never
writes a head), of a run the expand release converted and then a v4 process committed over, and of a
**cancelled** v4 run. The trait default is `load_run`, which answers the same document in the
contract release; a store that keeps no head answers the whole state exactly as before. A
`head_version != version` is **stale**, not corrupt: the state is served when it is the v4 envelope
a v4 commit wrote (and the next step re-splits and rewrites the head), and a **tombstoned** run
(`state = null`, the head behind the version — a pre-S3 process failed a converted run) serves the
head, which is the only readable document. That comparison is the whole mixed-fleet story in the
read direction. A store that keeps no bodies (`keeps_bodies()` is `false`, the default) answers
`body_list` empty and ignores both fields, exactly as before. **A hand-built `RunUpdate { .. }`
literal stops compiling**: add `head: None, body: None` or use `RunUpdate::new`.

`RunUpdate` has a third public field, `write_key: Option<WriteKey>` (the commit's idempotency key, [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md) K1): a store keeps the key of the run's last commit and, when a commit names that key at `expected + 1`, returns the recorded record instead of a `Conflict`. **A store that destructures `RunUpdate`, and a hand-built literal, stop compiling**: name the field or use `RunUpdate::new`. The testkit's two K1 cases prove it.

Creating a run with a deterministic id gives idempotent "fire once" semantics, for example one run per
cron tick across all replicas. A second message on a conversation that has an open run gets
`ConversationBusy`; resume the open run instead.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md):

- [How each adapter keeps the contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract)
- [SQLite](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#sqlite)
- [Data caveats](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#data-caveats)
- [Adding a backend](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#adding-a-backend)
