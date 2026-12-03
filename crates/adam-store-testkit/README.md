# adam-store-testkit

The conformance suite every `adam_core::Store` implementation must pass, plus
two `Store` wrappers for tests: one injects faults, the other counts calls and
the state bytes that cross it.

## Where it sits

The **testkit** of the store port defined in
[`adam-core`](../adam-core/README.md). Adapter crates list it as a
dev-dependency and run the same cases, so "passes the testkit" means "behaves
like every other store". It is a library used from tests, not a runtime
dependency.

## API at a glance

* `store_conformance!(make)` generates one `#[tokio::test]` per case (53
  cases (two are the commit's write key, [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md) K1: a retry after a lost acknowledgement lands once, and a different write at the same version is a `Conflict`; **a store that does not store `RunUpdate::write_key` fails the first**): create/load, the millisecond precision of every timestamp (`.120` survives, finer truncates),
  `run_header` against `load_run` + `lease_until`, state round trip, a message whose state, commit and
  journal payload canonicalize (RFC 8785) to the bytes written, with numbers either side of 2^53, `i64`'s extremes, floats in
  exponent form, `-0` and names that sort differently by UTF-16 (what a turn signature of
  [ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md) covers; a `u64` above `i64::MAX` is left out, MongoDB
  refuses it), CAS
  conflicts, concurrent commits, journal ordering and first-writer-wins, a journal entry's signature
  (`adam-step/v1`) stored and returned byte for byte with an unsigned one as `None`, an entry
  changed after it was signed refused by `verify_step`, claim rules and
  exclusivity, busy runs that a claim leaves alone, lease expiry/renew/release, what `lease_until` reports, pinned claims and the
  run owner, one open run per conversation, purge, the listing of a caller's runs (scoped, ordered, keyset pages, status and time filters, literal prefixes including ones that hold or end in `/`, `count_runs`; two creates with different ids in one conversation leave one open run), and the push-notification configs: put/replace, list, delete, claim rules, exclusive claims under concurrency, commit, stale versions, removal with the run).
  `make` is a path to `async fn() -> Option<DynStore>`; `None` skips the suite.
* `blob_conformance!(make)` generates one `#[tokio::test]` per blob case (13 cases: put/get round
  trip, a 4 MiB round trip (a file artifact's cap), an idempotent put whose first bytes win, an
  unknown id answers `None`, `blob_stored` is false before a put and true after (and false for an
  unwritten id), empty bytes are a blob, a run's reference keeps a blob alive (including
after a commit that names a different one), a shared
  digest survives until the last referencing run is purged, `purge_blobs` respects its cutoff, `purge_finished` removes the run's references and the unreferenced blob, and a **refused commit changes nothing**: a commit to a run that is not there is `NotFound` and records no reference, and a commit refused as stale or as `ConversationBusy` records no reference of its own and drops none an earlier commit made). The cases that assert a purge deletes a digest write bytes unique to the run (a UUID in the content), so the suite passes twice in a row against the same database. Every case asserts `keeps_blobs()`: a store that keeps none is not
  given this suite. Blobs are global, so the cases take turns inside one test binary (the
  `BLOB_SUITE` lock, which the cases that purge take too); under nextest, where each test is its own
  process, `.config/nextest.toml` puts the same cases in one single-thread group. Runs are still
  isolated by agent name. `make` is the same `async fn() -> Option<DynStore>` as above.
* `body_conformance!(make)` generates one `#[tokio::test]` per body case (16 cases: a commit refused with `ConversationBusy` writes no row; a row that
  canonicalizes as it was written (the same message as above); an append writes
  only the rows after the head's `len`, so a generation holds the transcript once; the generation
  is stable across appends; a compaction starts a new generation and `gc_body` collects the old one
  with an explicit cutoff; a stale version is a `Conflict` (a real insert-then-lose race is the
  adapter's own test); a v4 first split writes the
  whole transcript under one generation (named by the runtime or by the store); the same transcript
  committed again adds no row; a non-contiguous index is refused; a purge removes the rows; an
  unknown generation is empty; a NUL in a head and in a row is stored as U+FFFD; every read serves
  the current head — `load_run`, `load_head`, `claim_due`, `open_run_for_conversation` and
  `list_runs`; a stale head serves the state; a tombstoned run whose head is behind the version
  serves the head (the repair of a run a pre-S3 process failed); and a head that is JSON `null` is
  not a head). Every case asserts `keeps_bodies()`: a store that keeps none is
  not given this suite. The purge and compaction cases take the `BLOB_SUITE` lock because
  `purge_finished` sweeps blobs in the same call. `make` is the same
  `async fn() -> Option<DynStore>` as above.
* `activity_conformance!(make)` generates one `#[tokio::test]` per `Store::activity` case (2 cases: a claimed run
  makes `busy` 1, a parked schedule due in an hour is `next_due_at`, an expired or released lease is not busy and
  another agent's runs are not counted; with no open run the answer is zero and no time). Give it only to a store
  that implements `activity`.
* `worker_leases_conformance!(make)` generates one `#[tokio::test]` per worker-lease case (3 cases:
  every run lease a worker holds goes, so its runs are claimable at once — by another worker's unpinned
  claim too — and the owner is not cleared, so a pinned run still comes back only to the same
  worker; another worker's lease is untouched: still reported by `lease_until`, unclaimable and
  renewable; and a lease the **owner does not hold** — w1 owns the run, w2 holds its lease — survives
  `release_worker_leases("w1")`, because the sweep keys on the lease holder, not the owner).
  `release_worker_leases` is **defaulted to a no-op**, so a store that does not implement it passes
  `store_conformance!`; give this suite only to a store that implements the
  release. `make` is the same `async fn() -> Option<DynStore>` as above.
* `headless_measurement!(make)` generates the `measure_the_headless_transcript` test: it runs
  `counting::measure_headless_transcript` through `make`, prints its `p2-headless:` line (a
  delivery-shaped commit between every split, so each split writes the whole transcript) and
  asserts only that the workload ran. `make` is the same as above; a store that keeps no bodies
  skips it.
* `transcript_measurement!(make)` generates the `measure_the_transcript_write` test: it runs
  `counting::measure_transcript_write` through `make`, prints its `p2-measure:` line and asserts the
  S0 bound — the 50 commits write under `50 × 20 KB` in all, and no commit writes over `20 KB`. The
  workload commits the contract shape (the tombstone, a head and the body rows; the store appends
  the delta). The bound is the **wrapper's** arithmetic — the bytes a commit hands the store — not
  the adapter's: the store's own bytes are `dev/p2-measure.sh`'s relation sizes and WAL deltas, which
  a PR quotes beside it. `make` is the same `async fn() -> Option<DynStore>` as above; `None`, or a
  store that keeps no bodies, skips it.
* `cases::*`: the cases as plain async functions taking a `DynStore`, for
  harnesses that do not use the macro.
* `counting::CountingStore`: wraps a `DynStore` and counts calls per `fault::Method` and the
  `state` bytes that cross it — every record read (`load_run`, `load_head`, `list_runs`,
  `claim_due`, `open_run_for_conversation`) and every successful `commit_run` write (its state, its
  head and the body rows it appends; the tombstone counts nothing) — through
  `calls(method)`, and forwards `gc_body`/`blob_stored`/`release_worker_leases` to the wrapped store
  (`GcBody`/`BlobStored`/`ReleaseWorkerLeases` calls),
  `state_bytes_read()`, `state_bytes_written()`, `commit_bytes()`, `max_commit_bytes()` and
  `reset()`. A commit that
  failed wrote nothing and is not counted; `migrate` is not counted, and neither is a record
  returned without its state (a `create_run` or `commit_run` echo). `run_header` is forwarded: an
  adapter that overrides it answers in one small read with no state; one that does not reads the
  record inside the adapter, which the wrapper cannot see — never measure reads with `run_header`.
  The read path of ADR 0055's S2b is what a measurement asserts: `Runtime::view` is one
  `LoadHead` and no `BodyList`, and `Runtime::state` is one `LoadHead` and one `BodyList` for a v5
  run (a v4 run answers from the record with no body read). A store
  whose `load_head` is the trait default answers the `LoadRun` the wrapper sees inside the adapter,
  which it cannot count: measure the head with `load_head`, as `adam-runtime`'s suite does.
* `counting::measure_transcript_write`: a **measurement helper, not a conformance case**. One run,
  `Measurement::COMMITS` commits of a 10 KB message in the contract shape (the tombstone, a head
  and the body rows), the last one `Done`, then purged; returns `Measurement` (`commits`,
  `total_written`, `max_commit`, `first_read`, `final_read`) and `report()`, the `p2-measure:` line
  `dev/p2-measure.sh` parses. It asserts nothing: the `transcript_measurement!` test prints the line
  and asserts the bound. The before/after numbers are in
  [ADR 0055](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0055-a-runs-state-is-a-head-and-an-append-only-transcript.md).
* `fault::FaultyStore`: wraps a `DynStore` and fails scripted calls
  (`fail`, `fail_always`, `fail_after_apply`, `heal`, `calls`, `calls_about(method, run)` (the calls that name one run), `injected`, and `claimed(run)`, how many times
  `claim_due` handed a run to its caller; and `fail_run` /
  `fail_run_after_apply`, which strike only the calls about one run, to break one link of a chain such as
  the message a finished child sends its parent; and `fail_nth(n, mode)`, which fails the `n`-th call from now **whatever its method**,
  once, with `total_calls()` and `struck()` (the `Strike` it hit: call, method, mode, run), the sweep's way in), with
  `fault::Method` and `fault::Mode` selecting the method and whether the
  operation is applied before the error is returned. `fault::Method` is **not** `#[non_exhaustive]`:
  a new variant breaks an exhaustive `match` on it (`ReleaseWorkerLeases` is the worker-lease
  sweep; schema version 5 part 1 added `PutBlob`,
  `GetBlob` and `PurgeBlobs`; part 2 added `LoadHead`, `BodyList`, `GcBody` and `BlobStored`).
  `fault::is_injected`
  tells an injected error from a real one.
* `skipped`: re-export of `adam_core::testing::skipped`.
* **Feature `stronger`** ([ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md), slice T1; not built without it, so a pull request is no slower):
  * `model` is the **reference model** of the `Store` contract: pure, in memory, built from the trait's documentation
    and **not** from `MemoryStore`. It answers each operation with the value or the refusal the documentation names
    (`Conflict { expected, actual }`, `ConversationBusy`, `NonDeterminism`, ...), and keeps its own clock (the contract
    takes the caller's `now`).
  * `properties` (with the submodules `faults` and `skew`) generates **sequences** of operations (creates, commits with versions, write keys, heads and bodies,
    blobs, the journal, claims with scopes and `busy`, leases, push configurations, listings, purge), applies each to the
    model and to the adapter, and compares **every answer** and, at the end, the whole observable state of every run.
  * `store_properties!(make)` (or `store_properties!(make, release_worker_leases = true)` for a store that implements the
    sweep) generates two tests: `store_agrees_with_the_model` (what is private to the case's agents) and
    `store_agrees_with_the_model_across_purge_and_blobs` (adds blobs, `purge_blobs`, `purge_finished`; the name carries
    `purge`, so nextest runs it in the single-thread sweep group). Each adapter crate has a `stronger` feature and a
    `[[test]] stronger_properties` with `required-features = ["stronger"]`.
  * **Seeds and counts.** A failure panics with the seed, the shrunk sequence, the diverging step and the replay line.
    `ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1` replays that case (case 0 uses the seed itself). `ADAM_TEST_CASES` (default
    32) and `ADAM_TEST_MAX_OPS` (default 20) set the counts; the **main counts** of the ADR are `ADAM_TEST_CASES=4096
    ADAM_TEST_MAX_OPS=80`. The seed defaults to 1 (a default run is the same everywhere); `ADAM_TEST_SEED=random` takes the clock, and the seed is printed on the first line.
  * `races` and `store_races!(make)` (slice T2) are the store's invariants **under concurrency**. `make` is an
    `async fn() -> Option<Stores>`: two handles over one database (two pools or clients, as two processes; the in-process
    stores name one handle twice, `Stores::one`) built with a **small pool** (four connections), because every case runs
    32 workers (`ADAM_TEST_RACE_WORKERS`) for 20 rounds (`ADAM_TEST_RACE_ROUNDS`). A barrier starts the workers
    together and a round that takes over 60 s fails, so a deadlock is a failure. The fifteen cases check the answers
    (one winner, the losers `Conflict`) and then the stored state read through the other handle: one winner per version,
    no lost write, a write-key retry lands once, a loser leaves no body row and no blob reference, a shared digest
    survives refusals, a claim never hands a run to two workers, a pinned run has one owner, a lease has one holder, a
    busy conversation admits one open run, the journal keeps one entry per key, a journal append beside a purge leaves no
    orphan, a push claim is exclusive, a push commit has one winner. Cases whose name carries `purge` sweep blobs and run
    in the single-thread sweep group. Each adapter crate has a `[[test]] stronger_races` with
    `required-features = ["stronger"]`.
  * `store_faults!(make)` (or `store_faults!(make, release_worker_leases = true)`; slice T3a) is the **fault sweep** and
    the **clock skew**. Ten tests per adapter. `store_survives_every_fault` and
    `store_survives_every_fault_across_purge_and_blobs` (blobs and the two sweeps; the name carries `purge`) run a
    **scripted run** (one hand-written script that touches every method, then `ADAM_TEST_CASES` generated ones, at most
    `ADAM_TEST_FAULT_SCRIPTS`, default 8, of `ADAM_TEST_MAX_OPS` operations at most `ADAM_TEST_FAULT_MAX_OPS`, default 30) through a
    `FaultyStore` once to count its `K` store calls, then again with `fail_nth(n, mode)` for **every** `n` in `1..=K`
    and **both** modes: `Before` (a request lost) and `After` (the call applied and its acknowledgement lost). After each
    fault every run is read back whole and compared with the model (the state before, or after, never a torn one),
    then the call is made again, as the runtime does (a retry with the write key returns the recorded record and changes
    nothing), and the script goes on to the end. A failure prints the fault, the call index and method, the step, the
    state found against the model's, the script, and a replay line (`ADAM_TEST_FAULT_SCRIPT`, `ADAM_TEST_FAULT_CALL`,
    `ADAM_TEST_FAULT_MODE=before|after` narrow a run to one fault). The six `store_agrees_with_the_model_*clocks` /
    `*_after_a_step_back_*` / `*_after_a_jump_back_*` tests run the property again with the three workers' clocks moved by a
    `Skew` profile (`equal`, `ahead`, `behind`, `spread`, `a_step_back_of_two_ttl`, `a_jump_back_of_an_hour`), each with
    `ADAM_TEST_SKEW_CASES` sequences, else `ADAM_TEST_CASES` up to `MAX_SKEW_CASES` (1024: six profiles at the main job's 4096
    would cost six property runs; the plain property keeps every case), and two
    deterministic cases (`a_fast_clock_takes_a_lease_early_and_the_old_owner_is_refused`,
    `a_clock_that_jumps_back_loses_the_lease_to_a_right_clock`) pin down the one-owner-row and refused-by-the-version
    rules. No new trait method, no seam: the caller's clock was already an argument of the store. Each adapter crate has a
    `[[test]] stronger_faults` with `required-features = ["stronger"]`. The proxy and the kills of the same ADR are T3b.
  * What the generator leaves out, and why, is in the
    [agent page of ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md).

```rust
async fn make_store() -> Option<adam_core::DynStore> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    Some(std::sync::Arc::new(PgStore::connect(&url).await.unwrap()))
}
adam_store_testkit::store_conformance!(make_store);
```

Cases isolate themselves with a unique agent name, so they run in parallel
against one shared database with no cleanup.

## Features and environment

One Cargo feature, `stronger` (the model and the property suite; adds `proptest`, already in the workspace). `ADAM_TEST_SEED`, `ADAM_TEST_CASES` and `ADAM_TEST_MAX_OPS` configure it (above). `sh tools/stronger-tests.sh` runs the stronger targets of every store crate with one printed seed (`--quick`, `--full`, `--only <adapter>`), and `.github/workflows/stronger.yml` runs it on `main` and `fix/tests/**`; `ADAM_TEST_RACE_ROUNDS` and `ADAM_TEST_RACE_WORKERS` set the race load. `ADAM_TEST_REQUIRE_DB=1` turns a skipped suite into a
failure (see `adam_core::testing`).

## Tests

* `tests/memory.rs`: runs the store suite, the blob suite, the body suite and the worker-lease
  suite against `MemoryStore` (always on).
* `claim_skips_busy_runs` (both scopes): runs named as `busy` are not claimed, with a live lease or an expired one,
  take no slot of the limit, and are not leased by the call that skipped them.
* `lease_until_reports_the_lease`: nothing before a claim or for an unknown run, the end of the claim, of a renewal, still the same after a commit and after a stranger's release, nothing after the holder's release, and an expired lease reported as it was.
* `worker_leases_*`: the sweep frees every run lease of the worker (the runs claimable at once, the owner kept), leaves another worker's lease alone, and leaves a lease the owner does not hold (the sweep keys on the holder, not the owner).
* Pinned-claim cases (`ClaimScope::Pinned`): an owned run is never given to another worker, not
  after a release, a commit or an expired lease; the first pinned claim sets the owner and an
  `Any` claim neither reads nor sets it; 4 workers racing on 48 runs split them exactly once and
  each gets back exactly its own.
* The `push_*` cases: a put creates then replaces (version, state and cursor reset, `created_at` kept), needs its run, lists per run in id order, round-trips configs with unusual keys, deletes idempotently; a claim takes only active, due configs of the asked agents, honours the limit and the lease, and 8 workers racing on 40 configs split them exactly once; a commit advances the version, drops the lease and fails with `Conflict` on a stale or replaced version and `NotFound` once deleted; configs go with their purged run.
* `src/fault.rs`: unit tests and a doctest of `FaultyStore` (including `fail_nth`).
* `src/counting.rs`: unit tests of the counters (calls per method, reads through `load_run`,
  `list_runs` and `claim_due`, the write total and its high-water mark, a failed commit that
  counts nothing, a forwarded header whose default read inside the adapter the wrapper cannot
  see) and a doctest of `CountingStore`.
* `tests/memory.rs` also runs `transcript_measurement!(make_store)`; the Postgres and MongoDB
  adapters run it in `tests/conformance.rs`. It is a measurement, not a case: the test asserts the
  S0 bound (under `50 × 20 KB` in all, under `20 KB` per commit).

The Postgres and MongoDB adapters run the suite from their own
`tests/conformance.rs`.

## See also

[`adam-core`](../adam-core/README.md),
[`adam-store-postgres`](../adam-store-postgres/README.md),
[`adam-store-mongodb`](../adam-store-mongodb/README.md), and
"To add a backend" in the [testing guide](../../docs/how-to/testing.md#adding-a-backend).
