# adam-store-mongodb

`adam_core::Store` on MongoDB 5.0+ through the official driver.

## Where it sits

An **adapter** of the store port in [`adam-core`](../adam-core/README.md),
checked by [`adam-store-testkit`](../adam-store-testkit/README.md). It is the
alternative to [`adam-store-postgres`](../adam-store-postgres/README.md); a
binary picks one at composition time.

## Evidence (feature `memory`)

`MongoEvidence` is the L2 [`Evidence`](../adam-memory/README.md) port (ADR 0093 decision 3, ADR 0096) over the collection
`adam_memory_evidence`: **one document per configured scope**, `{_id: "ev:<len>:<scope>", scope, wrote, records: [...]}`, so the
bound (`records_per_scope`) lives in the one document every writer of the scope meets, as `MongoMemory`'s audience limit does.
`submit` is one `findOneAndUpdate` (upsert) with an update pipeline that decides and writes; `gather` is one `find`, filtered on
`last_observed` in Rust. At the default 4096 records the document stays far under 16 MiB; a larger bound meets MongoDB's own
error. The document also holds `tombstones`, the promotion ids the scope forgot: `forget` is one `findOneAndUpdate` that filters the records out and adds the id.
`tests/evidence.rs` runs `evidence_conformance!` against it.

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
* `MongoStore::database()`, `SCHEMA_VERSION` (6).
* `MongoStore::gc_body(run, keep, before)`: delete the superseded body generations of `run` written before
  `before` (the commit path calls it with a one-hour grace; a test or an operator can pass its own
  cutoff). The generation the run's head names is never collected, whatever `keep` is.
* `Store::blob_stored(id)`: one `find_one` on `_id` in `adam_blob`, so a split that names a file an
  earlier commit uploaded does not send its bytes again.
* `Store::purge_blobs(before)` (and the sweep inside `purge_finished`) reads the blobs that **may be
  orphans**, not every blob (schema version 6). A blob document carries a token `gc` while it is a
  *candidate*: it is set when the blob is stored and whenever a reference to it goes away (a purge, a
  lost commit's cleanup); the sweep clears it for a candidate some run still names, and deletes the
  rest. The candidates eligible before the cutoff are read in `(gc_after, _id)` order from the partial
  index `adam_blob_candidate` (keyed by `gc_after`, below), so a sweep costs the candidates, not the
  database. The sweep is three steps: read a page with each token, check which digests a run names,
  delete the unreferenced ones **conditional on the token it read**. A commit that names blobs
  reads which of them are stored, inserts its references, re-tokens the candidates among them and
  reads again that every blob stored at the start still is. If the sweep's delete came before the
  re-token the commit sees the blob gone, removes its references and rows, writes no run and returns
  an error of class `Conflict` (retryable): store the blob again (`blob_stored` is false) and
  retry. If it came after, the token no longer matches and the delete removes nothing. So a commit
  never names a blob a sweep took. A digest that was not stored when the commit began (never
  uploaded) is not checked. `gc_after` is when a candidate becomes eligible: the first write, or
  the last `put_blob` of the same digest, which also re-tokens it, so a blob that was just put again
  is not taken by a cutoff older than the put (`created_at` stays the first write). Each commit
  with blobs costs two reads and one write more. `migrate()` marks every blob a version 5
  database holds, once, so the first sweep after the upgrade examines them all. A version 5 binary
  running beside a version 6 one does not mark the blobs it stores: the new sweep never reads them,
  so they stay (a leak, never a loss) until a version 5 sweep collects them; upgrade every writer.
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
`journal_put` first checks that the run exists (one `find`: a run that is gone writes nothing, and an entry found under its id is an orphan, deleted before the answer `NotFound`), then is one upsert whose `$setOnInsert` writes the fields only when the entry is not stored, asked for the document as it was **before**: `null`
means this call wrote the entry, then one check that the run is neither gone nor being purged (and the
entry is taken back out when it is); a document means an earlier writer won, and that one command is the
whole replay. A new entry is three round trips (`find`, `findAndModify`, `find`), a replay two. The check before the write is
what keeps a lost reply (and its retry) from answering for a run that is gone; the check after it is what makes
the write safe without a transaction: a purge tombstones the run before it deletes the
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
The guarantee table is in the [store adapters reference](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).

*Unverified:* the "MongoDB 5.0+" floor is the oldest server CI runs against
(`conformance` job), not a documented driver guarantee. The `mongodb` driver
requirement is `3.9` (verified 2026-09-29, `Cargo.toml`).

**No pool numbers.** This adapter does not implement `adam_core::PoolStats` (ANR-1536): the
`mongodb` 3.9.1 driver keeps its connection pool private — `cmap` is a private module and its
`PoolStatus` tracks only the pool's generation, not open, idle or a ceiling — so there is nothing
honest to report. A missing series beats a confident zero.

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

## Open runs by replay epoch

`Store::activity` answers `open_runs` (ANR-1575, ADR 0076) with one aggregation: the `runnable` and `parked` runs of the
named agents, grouped by the run's `head.epoch`, else `state.epoch`, else 0. A value that is not an integer in
`0..=u32::MAX` counts as absent, as in the SQL adapters. MongoDB has no generated fields, and the epoch is already in
the stored document, so nothing is written twice and no migration runs.

## The commit's write key

`RunUpdate::write_key` ([ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
K1; see [`adam-core`](../adam-core/README.md#the-commits-write-key)) is stored as the run
document's `last_write_key` member (`null` for a commit without a key). `commit_run` reads it with
the rest of the commit context: a commit whose key equals it, at `version = expected + 1`, returns
the document's record and writes nothing. No migration: a document without the member reads as no
key. **A break for code that destructures `RunUpdate`** (it must name the field).

## Durability

Every write is acknowledged from the journal. The store gives its collections the write concern of the `Database`
handle (a connection string's `w=`, `wtimeoutMS=`, `journal=`) **with `j: true` added**. The contract of `Store` is
that an acknowledged write survives a crash. A standalone `mongod` on its default (`w: 1`, no `j`) acknowledges
before the journal is flushed, so a `SIGKILL` lost an acknowledged commit (`acknowledged_writes_survive_a_server_kill`
lost one in 5 of 8 runs on MongoDB 8.0).

| Deployment | What an acknowledged write survives |
|---|---|
| standalone, any URI | a crash or `SIGKILL` of the server: the write is in the journal |
| replica set, URI with `w=majority` (or the server's default) | the above, and the loss of a minority of members |
| replica set, `w=1` in the URI | a crash of the primary only if it recovers; use `w=majority` for failover |

Precedence: the adapter never weakens what the URI asks. `w` and `wtimeoutMS` are kept as given, and `j` is only ever
raised (`journal=false` in a URI is overridden, because it would break the contract). A `Database` handle you pass to
`MongoStore::new` is read the same way. The cost is a journal flush per acknowledged write; on a local MongoDB 8.0 the
conformance, property, race and fault suites took about 15 to 50 percent longer (noisy, same machine).

## Tests: wire faults and kills (ADR 0095, T3b)

`tests/stronger_proxy_faults.rs` (a toxiproxy between the store and the database; the proxied client runs with `retryReads=false` and a 3 s server selection, so a
cut read fails at once) and `tests/stronger_kills.rs` (the server killed after acknowledged commits, a client process killed mid-commit), behind the feature
`stronger`. A commit is several commands (the rows, the references, then the head by compare-and-set), so the reply of one commit is cut at every 8 bytes to land
between them. They skip without `ADAM_TEST_TOXIPROXY_URL` and `ADAM_TEST_MONGODB_CONTAINER` (and fail under `ADAM_TEST_REQUIRE_TOXIPROXY=1`); `sh tools/stronger-tests.sh
--only faults` runs them.

## Tests: the memory model and races (ADR 0095, T6)

`tests/stronger_memory.rs` (feature `stronger`, which now also enables `memory`) plays random sequences of `MongoMemory` against the reference model of `Memory`
and starts 32 writers on two clients of four connections each (the audience limit, the last free slot, a retried record, a record against a retire, concurrent retirements,
two scopes). The model's cause pool is larger than twice the bound: the adapter keeps every retired lesson, like the others.
`sh tools/stronger-tests.sh --only mongodb` runs it.

## See also

[`adam-store-postgres`](../adam-store-postgres/README.md), the other adapter;
[`adam-error`](../adam-error/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md):

- [Schema version 5, part 1: file bytes out of the run](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#schema-version-5-part-1-file-bytes-out-of-the-run)
- [Schema version 5, part 2: the head and the transcript](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#schema-version-5-part-2-the-head-and-the-transcript)
- [Schema version and the owner field](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#schema-version-and-the-owner-field)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#errors)
- [Features](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#features)
- [Properties against the reference model](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#properties-against-the-reference-model)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md#tests)
