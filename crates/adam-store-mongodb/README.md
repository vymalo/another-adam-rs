# adam-store-mongodb

`adam_core::Store` on MongoDB 5.0+ through the official driver.

## Where it sits

An **adapter** of the store port in [`adam-core`](../adam-core/README.md),
checked by [`adam-store-testkit`](../adam-store-testkit/README.md). It is the
alternative to [`adam-store-postgres`](../adam-store-postgres/README.md); a
binary picks one at composition time.

## Cross-process signals

There are none. A standalone `mongod` has no change streams (they need a replica
set), and this adapter promises to work on one, so workers of other processes
find new runs by polling `claim_due` (`poll_interval`), and a cancel issued by
another process reaches a running step at its next cancel poll
(`cancel_poll_interval`, 1 s by default). The
[`adam-notify-postgres`](../adam-notify-postgres/README.md) adapter needs a
PostgreSQL, so it fits when that is the store (or one on the side); otherwise
accept the poll latency.

## API at a glance

* `MongoStore::connect(uri, db)`: connect and use database `db`.
* `MongoStore::new(database)`: reuse your application's `Database` handle.
* `MongoStore::with_collection_prefix(prefix)`: collection-name prefix
  (default `adam_`; alphanumerics, `_` and `-`, at most 40 characters).
* `MongoStore::database()`, `SCHEMA_VERSION` (5, parts 1 and 2).
* `MongoStore::gc_body(run, keep, before)`: delete the superseded body generations of `run` written before
  `before` (the commit path calls it with a one-hour grace; a test or an operator can pass its own
  cutoff).
* `Store::blob_stored(id)`: one `find_one` on `_id` in `adam_blob`, so a split that names a file an
  earlier commit uploaded does not send its bytes again.
* `create_run` and `commit_run` return the record with `state` set to `null`: the caller supplied the
  state, and returning it would convert the document back on every transition. `load_run`,
  `load_head`, the claim, `open_run_for_conversation` and the listings answer the **contract
  document**: the current head when `head_version == version`, the stored `state` otherwise (ADR 0055,
  the contract release). `journal_put` returns the stored payload (the loop decodes the step's
  outcome from it).
* `run_header` is one `find_one` projected to the header and `lease_until`: the state is never read,
  so a reader that only needs the run's own bookkeeping (a cancel watch, a parent check) pays for one
  small document.
* `codec::{json_to_bson, bson_to_json, encode_key, decode_key}`: the reversible key escaping
  (`$ref`, dotted, empty keys, NUL). Ordinary keys are stored verbatim, so
  `state.messages.0.role` is still a valid query path. The store replaces a NUL with U+FFFD before
  the codec (`adam_core::storable`), so the NUL escape is for data written before ADR 0051 and for
  direct users of the codec.
* The `Store` implementation: call `migrate()` once at boot. It replaces a NUL
  with U+FFFD before the codec (`adam_core::storable`), as every adapter does
  ([ADR 0051](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0051-a-nul-is-stored-as-the-replacement-character.md)).

A commit reads the current document projected to the metadata it needs (`agent`, `conversation_id`,
the version, the parent and the creation time, and only the head's `body` — not its agent or
artifacts): it never reads the state it is about to replace.
`journal_put` is one upsert whose `$setOnInsert` writes the fields only when the entry is not stored, asked for the document as it was **before**: `null`
means this call wrote the entry, then one check that the run is neither gone nor being purged (and the
entry is taken back out when it is); a document means an earlier writer won, and that one command is the
whole replay. A new entry is two round trips (`findAndModify`, `find`), a replay one. The check after the
write is what makes it safe without a transaction: a purge tombstones the run before it deletes the
journal. The entry's `signature` is stored as
a string, or `null` for an entry without one (the runtime's `adam-step/v1` signature,
[ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md) decision 2); a document written
before the member existed reads as `None`, so no migration is needed. `lease_until` reads one field.

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};

let store = adam_store_mongodb::MongoStore::connect(&uri, "myapp").await?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```

Every operation is a single-document atomic write, so a standalone `mongod`
is enough (no multi-document transactions). Integers above `i64::MAX` are
rejected with `StoreError::InvalidInput`. A NUL in a string or a key is stored
as U+FFFD (`adam_core::storable`), as in every adapter. Time is truncated to
milliseconds and kept as a BSON date: `Bson::DateTime::from_millis(timestamp.as_millisecond())` on
the way in, `Timestamp::from_millisecond(..)` on the way out, so the stored dates are the ones the
adapter wrote before [ADR 0057](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0057-time-is-jiff-with-the-bytes-chrono-wrote.md).
The guarantee table is in the [store adapters reference](../../docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).

*Unverified:* the "MongoDB 5.0+" floor is the oldest server CI runs against
(`conformance` job), not a documented driver guarantee. The `mongodb` driver
requirement is `3.9` (verified 2026-09-29, `Cargo.toml`).

## Schema version 3: the push collection

`<prefix>push` holds the A2A push-notification configs: `_id` is `"<run id>:<config id>"`, with
`run_id`, `agent`, `owner`, `config` (the webhook credentials as the client gave them) and
`cursor` as BSON, the scheduling fields (`state`, `next_attempt_at`, `lease_until`) and `version`.
Indexes: `(agent, state, next_attempt_at)` for claiming and `(run_id, id)` for listing. Runs get `adam_list`
(`agent, conversation_id, updated_at -1, _id -1`) for `list_runs`, which matches a conversation prefix with an anchored,
escaped regular expression: a listing of one conversation is read in index order, while a prefix is a range over the
index, so its page is a blocking sort of the matching runs. Putting a configuration is one upsert (`$set` the fields, `$inc` the version,
`$setOnInsert` the run and the creation time) and the check that the run lives, which takes the
configuration back out when it does not. Claiming is
a loop of `findOneAndUpdate` (each atomic on its document, so two workers never lease one config),
progress is `findOneAndUpdate({_id, version: expected})`, and the purge deletes a purged run's
configs after its journal. Still single-document writes only, so a standalone `mongod` is enough.

## Schema version 4: the status-filtered listing index

`adam_list_status` (`agent, status, conversation_id, updated_at -1, _id -1`) is the same listing with a status filter.
`status` is an equality bound before `conversation_id`, so the index yields the runs of that status and the prefix is a
range inside it: a page fetches its own rows instead of every candidate the filter excludes (`explain` on 2 000 runs:
10 documents examined for a page of 10, against 500 fetched to test the filter without it). It serves the order of a
listing of **one conversation** (`agent`, `status` and `conversation_id` are equalities, so `updated_at, _id` is the
index's order and no sort runs); a **prefix** listing — the default `ListTasks` path — still sorts its matches, because
the range on `conversation_id` breaks the order. The index bounds that sort to the matching entries and keeps the state
of the ones it drops out of it. Neither listing index carries `purging`: a tombstoned run is left out of `commit_run`,
and a listing may show one until the sweep deletes it — up to a batch of deletes, or the next sweep after a crash.

`ensure_indexes` matches an existing index **by name only**, so a future change to `adam_list_status`'s keys needs a new
name: reusing the name would leave every existing database on the old keys, silently.

## Schema version 5, part 1: file bytes out of the run

`<prefix>blob` holds the bytes: `_id` is the digest (64 lower-case hex, a SHA-256), `bytes` is a
binary, `size` its length and `created_at` when it was first written; the GC index `adam_blob_gc`
is `{created_at: 1}`. `<prefix>run_blob` is the append-only set of digests one run references,
one document per commit attempt and digest, `_id = "<run>:<digest>:<attempt>"` (documents of the earlier form `<run>:<digest>` are still read: readers match on `run_id` and `digest`, never on the `_id`), with `run_id` and `digest`, indexed by `adam_run_blob_digest` (the GC's
"does any run name this digest") and `adam_run_blob_run` (a purge batch's "which digests does this
run name"). A `put_blob` is one `insertOne`; a duplicate key is a no-op, because the bytes behind a
digest never change.

A commit inserts its references **before** the CAS, in one unordered `insertMany` with a fresh attempt token in each
`_id`: there is no cross-document transaction, so a commit that loses the CAS removes exactly the documents it wrote,
and never the one a racing commit naming the same digest relies on (with one document per `(run, digest)` the
inserter's cleanup took the winner's reference; `a_shared_digest_survives_refusals_purge`, ADR 0095 T2). A digest a run
names in several commits is several documents. A commit whose run was purged between the refs and
the CAS removes them itself.

`purge_finished` deletes the purged runs' references and sweeps unreferenced blobs written before its
cutoff; `purge_blobs(before)` is the explicit knob. The sweep pages candidates by `_id`, so a batch
that is entirely referenced still moves on, and a digest a surviving run names is kept however old
it is. Nothing is rewritten by the migration: a version 4 run document has no blob field at all.

`RunUpdate` gained the public field `blobs` — a delta the store unions; a commit that names none
keeps the earlier ones — so **a hand-built `RunUpdate { .. }` literal stops compiling**: add
`blobs: Vec::new()` or use `RunUpdate::new(..)`/`.blobs(..)`. The four blob methods are
**defaulted** on `Store`, so a store of your own that keeps no blobs still compiles and behaves as
before.

## Schema version 5, part 2: the head and the transcript

A run document gains `head` (the v5 document the runtime writes beside `state`) and `head_version`
(the version the head was written at). Nothing is rewritten by the migration: a version 4 document
has neither field, and `{head_version: null}` matches a missing field, as `owner` did for version 2.
A commit that writes a head sets both. In the contract release every commit of a v5 run writes the
head — a delivery, a cancel and a park re-encode the one they read — so it stays current; a v4
commit (a process of the expand release) leaves both alone, so the head becomes stale
(`head_version < version`) and every read serves the whole `state` — unless the state is the
tombstone (a pre-S3 process failed a converted run), in which case the head is served.

`<prefix>body` holds the transcript, **append-only per generation**: `_id =
"<run>:<generation>:<idx>"`, `run_id`, `generation` and `writer` (binary UUIDs), `idx` (int),
`message` (BSON through the codec) and `written_at`. Indexes: `adam_body_generation` (`run_id, generation, idx`) for reading a generation in order, `adam_body_gc` (`written_at`) for the sweep.

A commit resolves the generation: `RunUpdate.body.generation` names a new one (a compaction, or a
first split), else the current head's, else a new UUID. It writes only the rows after the old head's
`len` for an append (all rows for a new generation), **before** the CAS, in one unordered
`insertMany` (duplicates ignored), then **checks completeness**: `inserted + duplicate_keys ==
rows.len()`. A duplicate is this attempt's own row when its `writer` is this attempt. A duplicate
written by **another** attempt is read back with `adam_body_generation` over the attempted range: if
every foreign row has the message this attempt would write, it is **adopted** and the CAS decides
whose head names it; else if every foreign row is older than the orphan grace (5 minutes, far longer
than the insert→CAS gap of a live attempt — milliseconds; the default lease is 30 s), its attempt
died before its CAS, so the rows are deleted and the insert retried once; else a live attempt owns
the slots and the commit is a `Conflict`; the version it names is the one the run reached, so the attempt re-reads it (up to 200 round trips, no timer) while the live attempt has not moved it yet, and only if it never moves (that attempt died) does it name the version the run is at (`a_loser_leaves_no_body_rows`, ADR 0095 T2). The runtime drops the result of a conflict and the next
claim steps the run again. After a crash in the insert→CAS window the run is re-stepped and each
attempt's result is dropped until the grace expires — minutes of wasted store round trips; the
journaled steps replay, so no model call or tool side effect is repeated. A run wedged by an older
binary is cancelled by an operator. Any other write error, and any **write-concern** error (the write
may or may not have landed), aborts before the CAS — a head never names a generation that is missing
a row. The refs go next, then the CAS, then the GC: the superseded generations of the run written
more than an hour ago are deleted. A commit that loses the CAS, or is refused with `ConversationBusy`
(a duplicate `open_key`), deletes the rows and refs its `writer` added (the references this commit
inserted, not the ones an earlier commit made, and never a row or digest the winner's head names),
so a loser cannot poison the next append and a refused write changes nothing. The cleanup runs on
the refusal only: the commit that succeeds makes no extra call. Every refusal that needs no write
(a stale version, a missing run, an unstorable state or version) is decided before the first row. `load_head` is one **projected** `find_one` (the head and the record's own fields,
never `state`) when `head_version == version`; a stale, absent or null head falls back to a second,
full read, which serves the state when it is a v4 envelope and the head when the state is the
tombstone (a run a pre-S3 process failed).

`purge_finished` deletes the purged runs' body rows with their journal and references. The body
methods are **defaulted** on `Store`; `RunUpdate` gained the public fields `head` and `body`, so a
hand-built literal stops compiling (see [`adam-core`](../adam-core/README.md#transcripts-the-head-and-the-body)).

## Schema version and the owner field

The owner field is schema version 2. Version 2 adds an `owner` field to run documents, set by the first pinned
claim (`ClaimScope::Pinned`, see
[`adam-core`](../adam-core/README.md#claim-scope-and-the-run-owner)). No data is rewritten: a
document without the field reads as `owner: null` (`{ owner: null }` matches a missing field), so
version 1 documents are unowned. `migrate()` only raises the `schema_version` document to 2
(`$lt` guard, never lowered). The pinned claim adds `$and: [{ $or: [{ owner: null }, { owner:
worker }] }]` to the candidate filter **and** to the `updateMany` filter, which MongoDB
re-evaluates per document under its write lock, and `$set`s `owner` in that same `updateMany`. So
two workers cannot both take an unowned run, and the owner is written atomically with the lease.
`release_lease` leaves `owner` alone.

The runs the caller says it is stepping (`busy`, see
[`adam-core`](../adam-core/README.md#runs-the-caller-is-stepping)) are left out of the candidate
filter with `_id: { $nin: busy }`; the `updateMany` then selects by the ids of the candidates, so it
cannot take one either.

## The commit's write key

`RunUpdate::write_key` ([ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
K1; see [`adam-core`](../adam-core/README.md#the-commits-write-key)) is stored as the run
document's `last_write_key` member (`null` for a commit without a key). `commit_run` reads it with
the rest of the commit context: a commit whose key equals it, at `version = expected + 1`, returns
the document's record and writes nothing. No migration: a document without the member reads as no
key. **A break for code that destructures `RunUpdate`** (it must name the field).

## Errors

Failures are `adam_core::StoreError` (see [`adam-core`](../adam-core/README.md#errors)
and [`adam-error`](../adam-error/README.md)). A driver error becomes
`StoreError::Backend { class, source }`, with the `mongodb` error as the source
and this adapter's choice of class:

| Driver error | Class |
|---|---|
| labelled `TransientTransactionError` or `RetryableWriteError`; I/O, DNS, pool cleared, server selection, transaction | `Transient` |
| a reply that cannot be decoded (BSON deserialization, invalid response) | `Corrupt` |
| authentication failed | `Unauthenticated` |
| invalid argument, invalid TLS configuration | `Invalid` |
| any other rejected command | `Internal` |

The adapter's own checks are `InvalidInput` (an integer above `i64::MAX`, a bad
collection prefix) and `Corrupt` (a non-finite number in stored state, a
malformed escaped key, a journal entry that vanished).

## Features

| Feature | What it adds |
|---|---|
| `memory` | `adam_store_mongodb::memory::MongoMemory`, the L2 `Memory` port of [ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) decisions 4, 5 and 10, over one collection. One document per lesson, keyed by the adapter's **scope**, the audience and the root cause, so two scopes on one database never read each other's lessons. Every method refuses an empty configured scope before it queries, as the reference does. The rules are `adam_memory::prepare`'s — the same call the reference adapter makes — and a single document is written at a time, so a standalone `mongod` is enough. The lessons of one audience are **one document** (`_id` `aud:<scope length>:<scope><audience>`, a `lessons` array), and every operation is one atomic single-document call ([ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md) phase E): `record` is one `findOneAndUpdate` with an update pipeline whose condition enforces the limit (a root cause that already serves is an update, otherwise the audience must serve fewer than the limit) and replaces the lesson of its root cause, keeping `created`; `recall` is one `find` with a projection; `retire` is one pipeline update. There is no second collection, no grace period and no window between two calls, so sixteen writers on one audience, a stalled writer or a crash cannot exceed the limit or leave a half-written state. A served lesson is never evicted; a retired lesson is kept, up to twice the limit in all, then the oldest-written retired lesson is dropped. At the default bounds the document stays at a few hundred KiB, far under MongoDB's 16 MiB. **Breaking (2026-11-29):** lessons written by the earlier layouts (a document each, then slots in `<collection>_audiences`) are not read and not migrated, because nothing was in production; drop the old collections or leave them (they cannot collide with the new documents). `SLOT_GRACE` and `AUDIENCES_SUFFIX` are removed. Pipeline updates need MongoDB 4.2. Off by default: a run store does not need it. The port is async (ADR 0093 decision 1) and the adapter uses the driver's async API directly (the `sync` feature of `mongodb` is no longer enabled): `MongoMemory::new` takes the async `mongodb::Database`, `MongoMemory::connect` is `async`. |

With `memory` on, `tests/memory.rs` runs the L2 conformance suite (`adam_memory_testkit::lesson_cases`,
all fifteen cases, awaited under `#[tokio::test(flavor = "multi_thread")]`) against a real MongoDB, each case on its own collection per process so a second
run starts empty; it skips without `ADAM_TEST_MONGODB_URI` unless `ADAM_TEST_REQUIRE_DB=1`. CI enables
the feature in the conformance job, which is where MongoDB is.

## Properties against the reference model

Feature `stronger` (off by default) builds `tests/stronger_properties.rs`: `adam_store_testkit::store_properties!`, random sequences of operations compared with the reference model ([ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md), slice T1). Run it with `cargo test -p adam-store-mongodb --features stronger --test stronger_properties`; `ADAM_TEST_SEED`, `ADAM_TEST_CASES` and `ADAM_TEST_MAX_OPS` are described in the [testkit README](../adam-store-testkit/README.md). Slice T2 adds `tests/stronger_races.rs`: `adam_store_testkit::store_races!`, 32 workers per case on two store handles (two clients with a pool of four connections); run it with `cargo nextest run -p adam-store-mongodb --features stronger -E 'binary(stronger_races)'` (`ADAM_TEST_RACE_WORKERS`, `ADAM_TEST_RACE_ROUNDS`). Slice T3a adds `tests/stronger_faults.rs`: `adam_store_testkit::store_faults!`, a fault at every store call of a scripted run in both modes (the call failed before it ran, or after, with its acknowledgement lost), the state compared with the model after each and the next call checked, and the property again under skewed clocks; run it with `cargo nextest run -p adam-store-mongodb --features stronger -E 'binary(stronger_faults)'` (`ADAM_TEST_FAULT_SCRIPTS`, `ADAM_TEST_FAULT_MAX_OPS`, and the replay variables in the [testkit README](../adam-store-testkit/README.md)).

## Tests

`tests/conformance.rs` runs the shared suite, the blob suite and the body suite (six cases: round
trip and order, an idempotent retry, a superseded set, a headless commit leaving the head stale, sets
per run, and the purge), checks that a version 1 document (no `owner` field) is claimable and then
pinned, and adds three adapter-local cases: a head stored with its `head_version` and a headless
commit leaving both alone (including a version 4 document with neither field), a partial body insert
aborting before the CAS (a `collMod` validator rejects one row of a set, so the other lands and the
commit must refuse it), and the body GC with an explicit cutoff; `src/codec.rs` has property
tests of the key escaping; `src/lib.rs` has unit tests of the error classes
(`driver_errors_are_classified_by_what_they_mean`,
`the_driver_error_is_kept_as_the_source`), of the body completeness check
(`a_body_insert_is_complete_only_when_every_row_landed`), of what a write returns
(`returned_value_tests`: the cleaned value it stored, without converting the stored document
back to JSON) and of the round trips a journal entry costs (`round_trip_tests`, counting the
driver's command events: a journal entry, a claim, the activity, a push put). `body_loser_tests` covers the loser path (its rows and refs deleted, an
identical foreign row adopted, a live conflict, an orphan collected, a loser past the winner's
`len`, a lost CAS with no body cleaning its refs, the commit context reading only the head's body)
and the `load_head` cases: a current head served without the 12 MB state the run still carries (the
driver's command monitor proves the projection), a stale head reading the whole state, a null head
falling back, and the projected `find` itself.

| Variable | Meaning |
|---|---|
| `ADAM_TEST_MONGODB_URI` | server to test against; unset means the suite is skipped |
| `ADAM_TEST_MONGODB_DB` | database name (default `adam_test`) |
| `ADAM_TEST_REQUIRE_DB` | `1`: an unset URI fails instead of skipping (CI sets it) |

```sh
docker compose up -d   # from the repository root
ADAM_TEST_MONGODB_URI=mongodb://localhost:27017 cargo test -p adam-store-mongodb
```

CI runs it against MongoDB 5.0 and 8.0.


`tests/baseline.rs` and `tests/memory_baseline.rs` (`#[ignore]`d, B1 of ADR 0094; the second needs the feature `memory`): the server commands the driver starts per `Store` and `Memory` operation (from its command events, handshakes ignored) and the latency (p50, p99, min); `ADAM_B1_N` is the count. `ADAM_TEST_MONGODB_URI=… cargo test -p adam-store-mongodb --features memory --test baseline -- --ignored --nocapture`.

## See also

[`adam-store-postgres`](../adam-store-postgres/README.md), the other adapter;
[`adam-error`](../adam-error/README.md).
