# adam-core

The seam every durable-state backend implements: the `Store` trait, the run
and journal types, and an in-memory reference store. Also the turn key port
`TurnKeys` and the turn signature of [ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md)
(slice T1), the COSE and CBOR helpers that check an envelope's shape (`turn::cose_header`), and RFC 8785
canonical JSON (`jcs`). It holds no run-certificate port: adam signs no model call (ADR 0104).

## Where it sits

Ports and adapters: this crate is the **port** for durable state. Adapters
are [`adam-store-postgres`](../adam-store-postgres/README.md) and
[`adam-store-mongodb`](../adam-store-mongodb/README.md); the reference adapter
`MemoryStore` lives here. Every adapter is checked by the shared suite in
[`adam-store-testkit`](../adam-store-testkit/README.md). It depends on no
database driver.

## Claim scope and the run owner

`Store::claim_due(agents, worker, scope, now, ttl, limit)` takes a closed
`ClaimScope`:

| Scope | Claimable runs | Owner |
|---|---|---|
| `Any` (default) | every due run without a live lease | neither read nor written: claiming works as before owners existed |
| `Pinned` | due runs without a live lease **and** with no owner, with `worker` as owner, or whose owner's lease ran out | the claim sets `worker` as the owner (an adopted run changes owner) |

A run's *owner* is scheduling data next to the lease, not part of `RunRecord` or the run state.
`release_lease` and `commit_run` leave it alone, so a released run comes back only to the same
worker. A lease that *ran out* is different from one that was released: the owner never gave the
run back, so the next pinned claim after the expiry adopts it and becomes its owner (the run's
workspace is not there; the new owner rebuilds it; see [ADR 0002](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0002-workspace-placement.md)). `adam-core` does not know
about `Placement`; the host maps `Placement::pins_runs()` to `ClaimScope::Pinned`
([`adam-host`](../adam-host/README.md)). The signature change is breaking for anyone who
implements `Store`; the conformance cases in
[`adam-store-testkit`](../adam-store-testkit/README.md) prove an implementation.

`Store::release_worker_leases(worker)` drops every run lease `worker` holds, so a restarted process
claims its runs at once instead of waiting for each TTL. Like `release_lease` it does not clear the
run's owner, so a released pinned run still comes back only to the same worker, and a lease held by
another worker is untouched. The caller must be the only live process using `worker` (in this
repository's deployment `WORKER_ID` is the pod name): the sweep releases every lease that id holds.
The method is **defaulted to a no-op**, so it breaks no implementer: a
store that does not implement it waits for the TTL. `MemoryStore` implements it; the suite
`worker_leases_conformance!` in [`adam-store-testkit`](../adam-store-testkit/README.md) proves an
implementation.

## Listing runs

`Store::list_runs(&RunQuery)` returns one page of runs ordered by `updated_at` descending and then `id` descending (what A2A's
`ListTasks` needs: most recently updated first, made total by the id), starting strictly after `query.after`, and
`Store::count_runs` how many match the filters (ignoring `after` and `limit`). The scope is required, so a listing cannot leak
another owner's runs by leaving a filter out: `ConversationScope::Prefix` for everything of an owner (the A2A server uses
`<subject>:`), `Exact` for one conversation. Every adapter serves a page from an index (Postgres compares the conversation id
in the `"C"` collation so a prefix is a range, MongoDB uses an anchored escaped prefix). Two more **required** `Store` methods:
breaking for implementers, proved by the `list_runs_*` and `count_runs_*` conformance cases.

## Reading a header

`Store::run_header(id)` answers a `RunHeader` — the run's id, agent,
conversation, parent, status, wake time, version, timestamps and lease, **never its state** — or
`None`. A reader that only needs the run's own bookkeeping (a parent check, a
step's cancel watch, a listing that builds its view from the record it already has) reads this
instead of `load_run`: the state is the largest member of a run, and for an `LlmAgent` it is the
whole transcript. `RunHeader::claimed(now)` applies the same rule as `RunView::claimed`: only a
runnable run, and only a lease that has not run out.

The method is **defaulted**, so it breaks no implementer: the default reads `lease_until` and
`load_run` and projects the record (two reads, in that order, for the same interleaving reason
`Runtime::view` reads them in that order). Both shipped adapters override it with one statement that
projects the header columns and the lease, and the conformance case
`run_header_matches_the_record` proves an implementation agrees with `load_run` + `lease_until`.

## File bytes

A file artifact's bytes are content-addressed: `adam_runtime::blob_id(&bytes)` is their SHA-256 as a
`BlobId`, and the runtime uploads them before the commit that names them, so they survive the later
commits of that run and are collected once no run references them. This crate keeps the address and
the four **defaulted** `Store` methods; it has no hash dependency, so it never computes a digest
itself.

| Method | What |
|---|---|
| `keeps_blobs()` | whether the store keeps file bytes out of a run's state. `false` (the default) means the bytes live in the state, as before |
| `blob_stored(id)` | whether the bytes of `id` are already there; defaults to `false` ("put it"). The runtime checks it before it sends a file again, so a file an earlier commit uploaded is not re-sent |
| `put_blob(id, bytes)` | store `bytes` under `id`; idempotent, and the bytes behind an id never change. A store that keeps none answers `InvalidInput` |
| `get_blob(id)` | the bytes, or `None` when none are stored (never written, or collected). A store that keeps none answers `InvalidInput`, as `put_blob` does |
| `purge_blobs(before)` | delete the blobs written before `before` that no run references; returns how many |

`RunUpdate` gained a public `blobs: Vec<BlobId>` field: **the ids the commit adds**, a delta the
store unions with the ids it already recorded, so a commit that names none keeps the earlier ones.
**A hand-built `RunUpdate { .. }` literal stops compiling**: add `blobs: Vec::new()` or use
`RunUpdate::new(..)` / `.blobs(..)`, which keep their meaning. `RunUpdate::new` is unchanged and
sets it empty, so every existing caller compiles.

`purge_finished` keeps its signature and extends its contract: a run's references go with it, and
the blobs no surviving run references and that were written before its `before` are deleted in the
same sweep. A digest shared by several runs survives until the last one is purged.

## The commit's write key

[ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
K1. `RunUpdate` gained the public field `write_key: Option<WriteKey>`, set with `.write_key(WriteKey::new(..))`.
A commit that landed and whose acknowledgement was lost is retried at the old version; without a
key that is a `Conflict` with `actual = expected + 1`, indistinguishable from another writer's
commit. With the key the store compares it with the key of the run's **last** commit: the same key
at `expected + 1` is the same commit, and the store returns the record it recorded and writes
nothing; a different or absent key at the same version is still a `Conflict`. A key names one
intended commit, fixed across its retries (the attempt's id and the commit's version are a good
key); reusing it for a different commit is the caller's bug. A commit without a key clears the
previous one, so a replay is only ever the last commit's.

**A break for implementers and for hand-built literals.** A `Store` that destructures `RunUpdate`
no longer compiles until it names `write_key`, store it with the run (the key of the last commit, a
nullable column or field), and return the recorded record when the run's version is `expected + 1`
and the keys are equal. A caller that builds a `RunUpdate { .. }` literal adds `write_key: None`, or
uses `RunUpdate::new(..)`, which sets it. `MemoryStore` does it; the testkit's
`commit_retry_after_a_lost_acknowledgement_lands_once` and
`commit_different_write_same_version_conflicts` are the cases. The runtime does not set a key yet.

## See also

[`adam-store-testkit`](../adam-store-testkit/README.md),
[`adam-runtime`](../adam-runtime/README.md) (the consumer of `Store`),
[`adam-error`](../adam-error/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#api-at-a-glance)
- [Transcripts: the head and the body](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#transcripts-the-head-and-the-body)
- [Turn keys and signatures](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#turn-keys-and-signatures)
- [Push configurations](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#push-configurations)
- [Runs the caller is stepping](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#runs-the-caller-is-stepping)
- [Time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#time)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#errors)
- [Features and environment](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#features-and-environment)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#tests)
