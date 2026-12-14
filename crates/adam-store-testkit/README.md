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

## Features and environment

One Cargo feature, `stronger` (the model and the property suite; adds `proptest`, already in the workspace). `ADAM_TEST_SEED`, `ADAM_TEST_CASES` and `ADAM_TEST_MAX_OPS` configure it (above). `store_properties!` also generates a fixed regression, `store_agrees_with_the_model_on_a_body_collected_then_retried` (`properties::body_gc_then_retry`, run by `properties::run_fixed`): a `gc_body` that names a generation other than the head's must leave the head's rows, so a resent append does not find them gone. `sh tools/stronger-tests.sh` runs the stronger targets of every store crate with one printed seed (`--quick`, `--full`, `--only <adapter>`), and `.github/workflows/stronger.yml` runs it on `main` and `fix/tests/**`; `ADAM_TEST_RACE_ROUNDS` and `ADAM_TEST_RACE_WORKERS` set the race load, and they scale the six race cases of `store_conformance!` too (`Load::smoke(n)`, in every build: `n` workers and one round when unset, so a pull request costs what it did; ADR 0095, T7). Which suite owns which invariant: `docs/how-to/testing.md`. `ADAM_TEST_REQUIRE_DB=1` turns a skipped suite into a
failure (see `adam_core::testing`).

**Wire faults and kills (ADR 0095, T3b, feature `stronger`).** `proxy`: a client of a toxiproxy server's HTTP API (over a `tokio` socket, no
HTTP crate), `Wire::{Requests, Replies { after_bytes }, Latency, Hang}`, `ProxyCut` (a `fault::Cut`), `route` (the proxy of one database for a
test, from `ADAM_TEST_TOXIPROXY_URL`, `ADAM_TEST_<NAME>_PROXY_PORT`, `ADAM_TEST_<NAME>_UPSTREAM`) and the macro `store_proxy_faults!(make)` (seven tests
per networked store; `between_commands = true` for a store that writes a commit as several commands). `kill`: `Container` (`docker` or `podman`,
`ADAM_TEST_CONTAINER_CLI`), `acknowledged_writes_survive_a_server_kill`, `a_killed_client_leaves_the_state_before_or_after` and the macro
`store_kill_faults!(make, container = "ADAM_TEST_<DB>_CONTAINER")`. `ADAM_TEST_REQUIRE_TOXIPROXY=1` turns a missing toxiproxy or container into a
failure. `ADAM_TEST_PROXY_SCRIPTS` (default 2) sets the generated scripts of a wire sweep.
`fault`: new `Cut` trait, `FaultyStore::cut_nth` and `Mode::Wire` (a **new variant** of the testkit's own `Mode`: a `match` over it must name it);
`Strike` of a wire fault has `mode` `Before` when the cut guarantees the request was lost and `Wire` when the call may have landed.
Adds the dependencies `adam-error` and, with the feature, `url`.

## Tests

* `tests/memory.rs`: runs the store suite, the blob suite, the body suite and the worker-lease
  suite against `MemoryStore` (always on).
* `claim_skips_busy_runs` (both scopes): runs named as `busy` are not claimed, with a live lease or an expired one,
  take no slot of the limit, and are not leased by the call that skipped them.
* `activity_epoch_conformance!(make)` (ANR-1575): `activity_counts_open_runs_by_epoch` holds that `Store::activity` answers `open_runs` as `Some` for every store (an empty map with no run, never unknown), counting open runs by the run's epoch (a state with no `epoch` is 0, a parked run with no wake time counts, a finished run and another agent's run do not, a commit that keeps the epoch keeps the count). The macro lost its `projects` argument: no adapter may answer unknown.
* `lease_until_reports_the_lease`: nothing before a claim or for an unknown run, the end of the claim, of a renewal, still the same after a commit and after a stranger's release, nothing after the holder's release, and an expired lease reported as it was.
* `worker_leases_*`: the sweep frees every run lease of the worker (the runs claimable at once, the owner kept), leaves another worker's lease alone, and leaves a lease the owner does not hold (the sweep keys on the holder, not the owner).
* Pinned-claim cases (`ClaimScope::Pinned`): an owned run is not given to another worker while
  it is released or after a commit, but is adopted (and the claimant becomes the owner) once the owner's lease expired; the first pinned claim sets the owner and an
  `Any` claim neither reads nor sets it; 4 workers racing on 48 runs split them exactly once and
  each gets back exactly its own.
* The `push_*` cases: a put creates then replaces (version, state and cursor reset, `created_at` kept), needs its run, lists per run in id order, round-trips configs with unusual keys, deletes idempotently; a claim takes only active, due configs of the asked agents, honours the limit and the lease, and 8 workers racing on 40 configs split them exactly once; a commit advances the version, drops the lease and fails with `Conflict` on a stale or replaced version and `NotFound` once deleted; configs go with their purged run.
* `src/fault.rs`: unit tests and a doctest of `FaultyStore` (including `fail_nth`).
* `src/proxy.rs`: unit tests of the HTTP response parser (plain and chunked) and of the address of the toxiproxy URL. The wire suites are in the store crates: `tests/stronger_proxy_faults.rs` and `tests/stronger_kills.rs` of `adam-store-postgres` and `adam-store-mongodb`.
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

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-testkit/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-testkit/README.md#api-at-a-glance)
