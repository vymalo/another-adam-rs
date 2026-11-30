# 0095: the evidence, the design details and the proofs

For people: [0095. The stronger tests check every adapter against one model](../../../docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md),
which states the decisions. This page holds what the suites build on (`path:line`), the numbers a budget starts from,
the third-party facts with their sources, the invariant-to-case map, and each slice's proof. It extends
[0094's page](0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md).

Surveyed at `origin/main` `444245f1` on 2026-11-29. **ADR 0094's code is not on `main` at this commit**: the B1 harnesses,
the pgmq path and the phase F and G numbers are on the branch `claude/thin-adapters` (`4ce62405`, `7b8a1abd`, `4f47f98d`).
Their paths below are marked *(0094 branch)*. Re-read every line number before a slice.

## What exists today

| Piece | Where | Use in this ADR |
|---|---|---|
| `store_conformance!` (51 cases, one `#[tokio::test]` each) | `crates/adam-store-testkit/src/lib.rs:50` | stays on every pull request (people page, 5) |
| `blob_`, `body_`, `activity_`, `worker_leases_`, `pool_stats_` conformance; `BLOB_SUITE` lock | `lib.rs:162`, `:198`, `:297`, `:244`, `:4282`; `:360` | stay; the property suite takes the lock for sweeps |
| The six race cases | `concurrent_commits_single_winner` `:1932`, `journal_concurrent_writers_agree` `:2119`, `claim_is_exclusive_under_concurrency` `:2396`, `pinned_claims_are_exclusive_and_stable_under_concurrency` `:3008`, `conversation_race_single_winner` `:3175`, `push_claim_is_exclusive_under_concurrency` `:3561` | take `Load { workers, rounds }` (T7) |
| `FaultyStore`: fail the n-th call, `Mode::Before` or `Mode::After` (lost acknowledgement), run-scoped | `crates/adam-store-testkit/src/fault.rs:164` (`fail_after_apply` `:195`, `fail_run_after_apply` `:214`, `Mode` `:109`, `Method` `:47`) | layer 1 of the fault suite |
| `CountingStore` | `crates/adam-store-testkit/src/counting.rs:74` | counts calls and state bytes, not statements |
| Memory testkits: `si_memory_conformance!`, `memory_conformance!`, `evidence_conformance!`, the sixteen-writers cases | `crates/adam-memory-testkit/src/lib.rs:1398`, `:1580`, `:2415`; `:778`, `:1354`, `:2370` | T6 |
| The in-memory store | `crates/adam-core/src/store/memory.rs:21` (one `Mutex<Inner>`) | an adapter under test; **not** the model |
| `test_env`, `require_db` | `crates/adam-core/src/testing.rs:39` | every new database case uses it (Rule 7) |
| `proptest` | root `Cargo.toml:136`; `proptest!` in `crates/adam-store-mongodb/src/codec.rs:216` and 18 other files | unit properties stay on pull requests |
| A killed process proved by the OS | `crates/adam-store-sqlite/tests/process.rs` (re-executes the test binary with `--ignored --exact`, `SIGKILL`) | the model for the client-kill case |
| nextest profiles `default`, `ci`; group `store-global-sweeps` by name filter | `.config/nextest.toml:34`, `:51`; a test that purges carries `purge` in its name | the sweep property carries `purge` |
| The main-only gate that opens and closes an issue | `.github/workflows/ci.yml:564` (`coverage`, `queue: max` `:574`), `:648` open, `:664` close | the model of the red-main job |
| The conformance archive and arms | `ci.yml:448`, `:476` | the `stronger` archive follows it |
| Database images | `compose.yaml:28` (PostgreSQL 18.7 by digest), `:46` (**`mongo:7`**), `:57` (Redis 8.2); CI: MongoDB 5.0 and 8.0 (`ci.yml:476`), coverage 8.0 | the stronger job runs MongoDB 5.0 and 8.0 like the conformance arms; compose is 7: see Questions |
| B1 harnesses, `ADAM_B1_N`, `ADAM_B1_ASSERT`, the min column *(0094 branch)* | `crates/adam-store-postgres/tests/baseline.rs`, `crates/adam-store-sqlite/tests/baseline.rs`, `crates/adam-store-mongodb/tests/baseline.rs`, `memory_baseline.rs`, `crates/adam-memory-redis/tests/baseline.rs` | become the performance gate |
| PostgreSQL concurrency cases and lock-mode test *(0094 branch)* | `crates/adam-store-postgres/tests/concurrency.rs` (`concurrent_commits_single_winner`, `two_claimers_never_both_own_a_lease`, `a_commit_locks_the_run_before_it_writes`, `each_write_function_takes_the_weakest_lock_that_serialises_it`, `blocked` helper at `:421`) | the deterministic gates generalise `blocked` |
| The pgmq path *(0094 branch)* | `crates/adam-store-postgres/src/queued.rs`, feature `pgmq`, `ADAM_STORE_WRITE_PATH` | the same suites run with `queue` when it merges |
| The caller's clock is an argument | `claim_due(.., now, ttl, ..)`, `renew_lease(.., now, ttl)` (`crates/adam-core/src/store/mod.rs:858`, `:871`) | skew is injectable with no server clock |

`docs/how-to/testing.md` has no page here yet (`.agents/docs/how-to/testing.md` does not exist); T5 creates the pair.

## The model and the property harness (T1)

* **Where.** `crates/adam-store-testkit/src/model.rs` (the model), `src/properties.rs` (generator, runner, the macro
  `store_properties!(make)`). The testkit gains `proptest` and `proptest-state-machine` as dependencies behind its own
  feature `stronger`; adapter crates add `stronger = ["adam-store-testkit/stronger"]` and
  `[[test]] name = "stronger_properties" required-features = ["stronger"]`. Without the feature the target is not
  built (*verified 2026-11-29*, below), so the PR build is unchanged.
* **The model** keeps `BTreeMap`s: runs (record, lease holder and expiry, owner pin, open key), journal `(run, seq)`,
  bodies `(run, generation, idx)`, blobs and `run_blobs`, push configs `(run, id)`. It applies the contract of the `Store`
  trait documentation (`crates/adam-core/src/store/mod.rs`): the version compare, first-writer-wins journal, claim rules,
  one open run per conversation, purge. It returns the `StoreError` **class** (Rule 6), never an adapter's variant.
* **Operations** (an enum, closed): `Create`, `Commit { run, version: Right | Stale | Future, update, key }`,
  `Retry(n)` (resend operation n with the same write key), `JournalPut`, `Claim`, `Renew`, `Release`, `ReleaseWorker`,
  the reads, `Push*`, `PutBlob`, `GcBody`, `Advance(duration)`, `Crash(n)`. A **crash** at operation n is an
  *ambiguous outcome*: the model forks into "applied" and "not applied"; after it the harness reads the run through the
  adapter, and the observed state must equal one fork, which then becomes the model's state. A third state fails.
* **Comparison.** After each step: the answer's value or error class, plus the run's record by `load_run`. At the end of
  the sequence: every run, journal, body, blob reference and push config through the listing calls. Timestamps are
  compared at the millisecond (the conformance suite already pins that precision).
* **Shrinking and seeds.** proptest's state-machine shrinking (below) removes transitions from the end, then shrinks
  the rest from the front. The runner prints the seed at the start; `ADAM_TEST_SEED` fixes it (set through the
  runner's configuration: whether `Config` has a fixed-seed field in the pinned proptest is *unverified*, check
  `Cargo.lock`). Failures persist to `proptest-regressions/` next to the test, **committed** (the fix PR adds the file).
* **Counts.** `ADAM_TEST_CASES` (cases) and `ADAM_TEST_MAX_OPS` (sequence length), read by the harness, not by
  proptest's own variable: main 4096 and 80; `--full` 1024 and 60; default 256 and 40; `--quick` 32 and 20. Time check at
  T1: a PostgreSQL operation costs 0.1 to 1.2 ms (B1 phase F, table below), so 4096 x 40 = 164,000 calls is about 1 to 3
  minutes; the 15-minute limit leaves room for MongoDB and a loaded runner.
* **Isolation.** A case creates its own agent name; runs of a case never see another's. The sweep property (purge,
  blobs) is its own test named with `purge`, so the nextest group serializes it.

## The concurrency suite (T2)

The case functions are `pub async fn name(store: DynStore, load: Load)` in the testkit; `store_conformance!` calls them
with `Load::SMOKE` (8 workers, 1 round), `store_races!` with the main load.

| Invariant (0094 decision 2) | Case | Check |
|---|---|---|
| no lost write | `no_lost_write` | N workers each read the run, append their id to its state and commit at the version they read, reloading on `Conflict`; the final state holds every id once and the version is 1 + N |
| no double apply | `one_write_key_applies_once` | N tasks send one commit with one write key; exactly one version step, every task gets the same record (K1) |
| a defined order | `versions_have_no_gap`, `journal_seq_has_no_gap` | commits and journal appends from N workers; versions 1..n, seq 0..n-1, no repeat; `journal_list` is ordered |
| one open run per conversation | `conversation_race_single_winner` (kept), `a_closing_commit_races_a_create` | N creates: one `Ok`, N-1 `ConversationBusy`; a create racing the commit that closes the run is either busy or a new run, never two open |
| one owner per lease | `claim_is_exclusive` (kept), `renew_and_expiry_race`, `a_stale_owner_is_refused` | N claimants, one winner; claim, renew, release with a short ttl and a stepped clock: at each read the store names at most one holder; a non-owner renew is `false` |
| a refused write changes nothing | `a_loser_leaves_no_trace` | losing commits carry a head, body rows, blob references and a push progress; the final state equals the winner's alone (compared with a sequential run of the winner) |

Extra shapes: **more workers than the pool** (N = 32 against the pool of 4, ADR 0092: a bound of 30 s per round turns a
deadlock into a failure); **two store instances** on one database (two pools, as two processes); **a scheduler shim** for
`MemoryStore` and SQLite: a wrapper that awaits a seeded gate before and after each call, so the order of calls between
tasks is a function of the seed (deterministic between calls, not inside one). **PostgreSQL gates** (extension of `blocked`
at `tests/concurrency.rs:421` *(0094 branch)*): a second connection holds `FOR UPDATE` on the run row; the test starts the
call, polls `pg_locks` until it waits, releases, and checks the outcome. MongoDB and Redis have no gate: barrier and rounds.
`loom`: not adopted (people page); revisit if a lock-free structure is added.

## The fault suite (T3)

* **Sweep.** For a scripted run of K store calls (create, claims, K1 commits with bodies, journal appends, a release),
  for each index n in 1..=K and each `Mode`, wrap the store in `FaultyStore` (`fail_run_after_apply`, `fail_run`), run the
  runtime's retry path, and compare the final state with the fault-free run's. With K1 the two are equal.
* **Proxy.** A compose profile `faults` adds toxiproxy in front of PostgreSQL, MongoDB and Redis (ports of their own, the
  stack's ports stay). The harness drives the HTTP API (`POST /proxies/{proxy}/toxics`, no client crate): `reset_peer` on
  the `upstream` stream is a request lost, on the `downstream` stream a lost acknowledgement, `timeout` and `latency`
  past `ADAM_PG_STATEMENT_TIMEOUT_MS` a stall; `limit_data` cuts mid-message. Each operation of the trait is run under each toxic; the
  next call, with the same write key, must give the answer the table of the people page (2) allows; `pool_numbers`
  (`the_pool_numbers_are_coherent`, `lib.rs:4230`) must be coherent afterwards (no leaked connection).
* **Kills.** (a) a backend terminated (`pg_terminate_backend`) while a function waits on a gate: the state is the one
  before; (b) the database container killed (`kill -9`) after M acknowledged commits and restarted: all M are there. **This
  leg needs `fsync = on` and `synchronous_commit = on`**, the image's defaults: B1 ran with both off, the fault job
  must not; MongoDB's acknowledgement level for (b) is *unverified* (read the driver's write concern in
  `crates/adam-store-mongodb/src/lib.rs` before the case); (c) a child process re-executed as `process.rs` does, killed at
  a random operation of a loop, the parent checks the acknowledged operations it was told about.
* **MongoDB mid-commit.** The commit with a body is several commands with a compensation (0094 page, *the other
  adapters*). The proxy cannot cut between two commands, so the case uses a counting hook that fails the n-th command
  (the driver's command events cannot fail a call: the case wraps the collection calls in a fault shim of the adapter's
  own, a test-only seam) and checks the repair path for a head newer than its body. MongoDB's `failCommand` fail point
  (`configureFailPoint`, needs a server flag) is the alternative; it is *unverified* and not used until read.
* **Clock skew.** Workers pass `now` offset by +-2 ttl, +-1 h, a step backwards, and equal instants; the property and
  concurrency cases run again under each offset. What must hold is the people page's (2). A fast clock steals a lease
  early by design; the old owner's commit is refused by the version.
* **Lossy notifier.** A `Notifier` wrapper drops, duplicates and delays signals (`crates/adam-notify-testkit`); a run must
  still progress by polling (Rule 5).

## The performance gate (T4)

* **Files.** `crates/<adapter>/tests/budgets.toml`: per operation, `max_statements` (exact) and `max_ratio` (to
  `load_run`; for Redis memory, to `recall`). The gate is the existing harness plus a checker; `ADAM_B1_ASSERT=1` stays
  as the inner statement assertion. The harness writes `b1.json` (min, p50, p99, count per operation); the job uploads it.
* **The rule.** `ratio = min(op) / min(reference)`, both over `ADAM_B1_N` = 500 calls (300 for MongoDB and Redis) in
  one process on one database; run twice, take each operation's lower ratio; red only above `max_ratio`. Statements are
  not noise-tolerant: they are the same on every machine, so any rise is red.
* **First budgets.** Recorded at T4 from three clean runs of the job on the CI runner: `max_ratio` = twice the highest
  of the three. Phase F's numbers give the scale (PostgreSQL 18.7, release build, min over 500, best of two, a shared
  4 vCPU VM; `load_run` 91 us):

  | Operation | min after (us) | ratio to `load_run` |
  |---|---:|---:|
  | `commit_run`: headless | 336 | 3.7 |
  | `commit_run`: head and first body (8 rows) | 696 | 7.6 |
  | `journal_put`: new entry | 296 | 3.3 |
  | `claim_due` (limit 1) | 882 | 9.7 |
  | `put_blob` (4 KiB) | 235 | 2.6 |
  | `gc_body` (nothing to collect) | about 100 (phase G) | 1.1 |
  | `purge_finished` (5 runs) | 463 | 5.1 |
  | memory `record` | 332 | 3.6 |

  These are scale, not budgets: the budgets are the CI runner's own numbers. Statements: 1 for every PostgreSQL operation
  (the non-determinism row reads 0 because `pg_stat_statements` does not record a failed statement: the gate asserts
  "at most 1").
* **pg_stat_statements in CI.** A service container takes an image and `options` (docker-create flags), not a server
  command (*unverified*: not re-read for this ADR), so the job starts the digest-pinned PostgreSQL 18.7 image itself:
  `docker run -d postgres:18.7@sha256:64c8b0d3... -c shared_preload_libraries=pg_stat_statements -c pg_stat_statements.track=top`,
  then `CREATE EXTENSION`. The extension is in the official image (the harness already runs
  `CREATE EXTENSION IF NOT EXISTS pg_stat_statements`, *0094 branch*). Locally, `dev/compose.stronger.yaml` is a compose
  override with the same command, in the pattern of `dev/compose.hooks.yaml`.
* **The queue path** has its own table (phase F: 4 to 6 ms p50 over the direct path, 13 to 18 statements) and is gated only
  when `pgmq` is built; a budget is a ceiling, not a promise that the queue ships.

## The workflow, the script and the red-main loop (T5)

* **Workflow** `.github/workflows/stronger.yml`: `on: push: branches: [main, 'fix/tests/**']` with `paths-ignore` for
  docs, plus `workflow_dispatch`. No `pull_request`. `concurrency: group: stronger-${{ github.ref }}`,
  `cancel-in-progress: false` (a pending run is replaced by GitHub, 0084; `queue: max` as the coverage job uses
  would test every merge and cost the minutes of every merge: not chosen, see Questions).
  Jobs: `archive` (build once with `--features` the three `stronger` features), then legs
  `properties` (matrix: memory, sqlite, postgres, mongodb 5.0 and 8.0, redis), `races`, `faults` (compose `faults` profile),
  `perf` (own PostgreSQL), `issue` (`needs` all, `if: always()`). Limits: each leg 45 minutes, the properties 15, races 10,
  faults 20, perf 10 in the plan; the workflow under 45 minutes wall.
* **nextest.** Profile `stronger`: `retries = 0`, `fail-fast = false`, `slow-timeout = { period = "60s", terminate-after = 20 }`,
  and the filter `-E 'binary(~stronger_)'` passed on the command line. A per-profile `default-filter` is *unverified*
  (the configuration page does not mention it); the command-line filter is used instead.
* **Script** `tools/stronger-tests.sh [--quick|--full] [--only postgres|sqlite|mongodb|redis|memory|faults|perf]`: picks
  `docker compose` or `podman compose` (whichever is installed; the stack is the same file), starts the services, exports
  the `ADAM_TEST_*` variables of `docs/how-to/testing.md`, sets the counts, runs `cargo nextest run --profile stronger
  --features ...`, and stops what it started. POSIX sh, `shellcheck` clean.
* **Issue steps** copy `ci.yml:648` and `:664`: title `the stronger tests are red on main`, the body names the run, the
  failing cases with their seeds (from the `--no-fail-fast` output) and `git log <last green>..<sha>`. The "last green" is
  stored as the issue's closing comment. The `fix/tests/**` runs never open or close the issue (`if: github.ref == 'refs/heads/main'`).
* **Merging a fix.** Whether the branch ruleset can require the `stronger` check on a pull request whose run was a
  `push` (the check attaches to the head commit's sha) is *unverified* and is the owner's setting: without it, "merge when
  green" is the author's duty, stated in `CONTRIBUTING.md` (T5 edits it, with `docs/how-to/testing.md` and its new agent page).

### As built (T5, 2026-11-30)

The properties and races exist for memory, SQLite, PostgreSQL and MongoDB; T5 wires what exists. Faults, perf and Redis legs are T3, T4 and T6.
`tools/stronger-tests.sh` takes `--quick` (default), `--full` and `--only <adapter>`, and does not start compose (the developer's databases, the
variables of [commands](../reference/commands.md#the-stronger-tests-adr-0095-t5)). The workflow has one `stronger` job in a two-row matrix (all adapters on MongoDB 8.0,
the MongoDB adapter on 5.0), not the leg-per-suite plan above; PostgreSQL and Redis images are `ci.yml`'s; `pg_stat_statements` waits for T4. The seed is made once by a
`seed` job. The `issue` job also runs on a manual dispatch with `issue: true` so the loop can be tried on a branch (title per ref); the compare link replaces
`git log` (no checkout). Unverified: the ruleset question above. (`queue: max` is not used here: actionlint 1.7.7 does not parse it, and the workflow's own group already serialises the `issue` job.)

## Invariants to check when a slice changes

1. The stronger targets are not built without the feature (`cargo nextest run --workspace --locked --features <CLAUDE.md line>` lists none of them).
2. No new case skips: each is gated with `test_env` (Rule 7), and the job sets `ADAM_TEST_REQUIRE_DB=1`.
3. No `retries`, no `#[ignore]` on a stronger case, no `skip`: grep the workflow and the profile.
4. A budget is never raised in the same pull request as the code it measures without the pull request saying why.
5. The model is not derived from `MemoryStore`; `MemoryStore` has its own `store_properties!` run.
6. Every random choice comes from the printed seed.

## Evidence (third-party facts)

| Claim | Status | Source |
|---|---|---|
| `proptest-state-machine`: a `ReferenceStateMachine` (State, Transition) and a `StateMachineTest` bound to the system; `prop_state_machine!` runs sequences (`sequential 1..20`); shrinking removes transitions from the end, shrinks the rest from the front, then the initial state; preconditions keep shrunk sequences valid | *verified 2026-11-29* | https://proptest-rs.github.io/proptest/proptest/state-machine.html |
| proptest saves the **seed** of a failing case in a `proptest-regressions` tree named after the source file, replays it before new cases, and recommends committing it | *verified 2026-11-29* | https://proptest-rs.github.io/proptest/proptest/failure-persistence.html |
| `PROPTEST_CASES`, the default case count, and a fixed-seed `Config` field | *unverified* (the page is silent); the harness reads its own variables | the same page |
| toxiproxy toxics `latency`, `bandwidth`, `slow_close`, `timeout`, `reset_peer`, `slicer`, `limit_data`, `packet_loss`; the HTTP API on port 8474 (`POST /proxies/{proxy}/toxics`, `stream` `upstream`/`downstream`, `toxicity`); `down` is a proxy disabled | *verified 2026-11-29* | https://github.com/Shopify/toxiproxy |
| toxiproxy's container image name, tag and digest | *unverified*: T3 pins it by tag and digest after reading the registry, as `compose.yaml` does for the others | — |
| loom permutes concurrent executions of a test under the C11 memory model, with state reduction; `SeqCst` loads and stores are treated as `AcqRel`; some executions (load buffering) are not explored; run with `RUSTFLAGS="--cfg loom"`. The README says nothing on I/O or a server or an async runtime | *verified 2026-11-29* (limits), *unverified* (that it cannot model them: inferred from the README's silence and its scope) | https://github.com/tokio-rs/loom |
| `required-features` on a `[[test]]` target: if a listed feature is off the target is skipped and not built | *verified 2026-11-29* | https://doc.rust-lang.org/cargo/reference/cargo-targets.html |
| nextest profiles are selected with `-P`/`--profile`; `retries` is a profile key that the command line overrides | *verified 2026-11-29* | https://nexte.st/docs/configuration/ |
| nextest `default-filter` per profile; filtersets with `-E` (the repository already uses `-E` on the command line and `filter =` in `.config/nextest.toml`) | `default-filter` *unverified*; `-E` use is the repository's own, `ci.yml:553` | — |
| A GitHub Actions service container cannot be given server arguments | *unverified* | — |
| A branch rule can require a check produced by a `push`-triggered workflow on a pull request's head commit | *unverified* | — |
| `pg_stat_statements` counts a statement only when it succeeds; `track = top` counts the client's statements, `all` the nested ones | *verified 2026-11-29* (0094's page, the PostgreSQL 18 manual) | https://www.postgresql.org/docs/18/pgstatstatements.html |

## Slice proofs

| Slice | Decisive cases | Broken on purpose (each must fail the named suite) |
|---|---|---|
| T1 | `store_properties!` green on memory, SQLite, PostgreSQL, MongoDB at the main counts, three seeds; the model's own tests (its answers on the conformance sequences equal `MemoryStore`'s) | the commit's version compare removed; `first-writer-wins` replaced by overwrite in the journal; `claim_due` ignoring the lease; the open key not enforced; `purge` removing a referenced blob; a `Crash` resolved to a third state |
| T5 | a dry run on a `fix/tests/t5-dry-run` branch; a throwaway red branch (a mutation) opens the issue on a run of `main`'s configuration through `workflow_dispatch`, the next green run closes it | the issue step's `if`; a deleted label |
| T2 | the table above; the PostgreSQL gates; 32 workers on 4 connections | `FOR NO KEY UPDATE` removed from `commit_run`; `SKIP LOCKED` removed from a claim; the write-key compare removed (0094's K1 mutation); the key compared but not stored; the run lock removed from `journal_put`. Each caught in 20 of 20 job runs; the gate cases catch the lock ones on the first run |
| T3a | the sweep green on every adapter; the skew re-runs and the two deterministic skew cases; the lossy notifier cases (built, [T3a built](#slice-t3a-built-2026-11-30)) | the write key not stored (a lost-ack retry double applies); a head committed without its body; a lease renew that ignores the owner; the caller's clock ignored by a claim; the worker's poll removed |
| T3b | the proxy cases per toxic; the kills (the compose profile `faults`) | a pool that leaks on a reset; a backend killed mid-commit that leaves a torn state |
| T4 | the gate on all adapters; five consecutive runs of the job on the CI runner with no red | an added statement to `commit_run` (red on the exact count); a deliberately slow function (a `pg_sleep(0.002)`: red on the ratio) |
| T6 | a model for `Memory`, `SiMemory`, `Evidence`; 32 writers on one audience stay within the limit on PostgreSQL, MongoDB, Redis, memory | the limit checked after the write (0094's M1 mutation); MongoDB's old load-and-replace form |
| T7 | the six race cases and the sixteen-writers cases take `Load`; green on `main` twice | — |

## What complicates the plan

1. **0094 is not merged.** The model needs K1's semantics (a retry with the same key returns the record) and the order
   rules; the queue path and the B1 harnesses are on `claude/thin-adapters`. T1 waits for the merge.
2. **MongoDB has no transactions** and its commit with a body is several commands; "never torn" is checked through the
   repair path, and the model's "applied or not" fork may be a third, repairable state for a moment. The case reads
   through the repair before it compares. The MongoDB memory is one document now (0094 phase E), so its limit is exact.
3. **`MemoryStore` is itself a store**, so the model cannot be its copy; the model is written from the trait's text, and a
   disagreement is first read as a defect in the doc comment of the trait, then in the code.
4. **Timestamps** have millisecond precision (conformance pins it); the model truncates the same way and the clock
   steps are whole milliseconds.
5. **Sweeps are global**: `purge_*` and blob sweeps delete across agents, so they cannot share a database with the
   parallel property; the `purge` name convention puts them in the one-thread group (`.config/nextest.toml:34`).
6. **A race has no seed.** A sequential property replays exactly; a concurrency round replays its operations, not the
   server's scheduling. A failed round is therefore turned into a gated, deterministic case in the fix (people page, 4).
7. **`compose.yaml` runs `mongo:7`**, CI runs 5.0 and 8.0: a local green on 7 does not prove 5.0. The script can take
   `MONGODB_IMAGE` (the compose file already reads port variables); changing the compose image is not part of this ADR.
8. **B1 ran with `fsync = off`**: its latencies are not a guide for the kill leg, which needs durability on.
9. **Runner cost**: about 40 runner-minutes a push (legs in parallel, 6 to 8 legs), against the coverage job's 60-minute limit.
10. **`podman compose`** is a thin front over a compose provider; whether the healthchecks and `--wait` behave as with
    docker is *unverified* here; the script waits itself (`pg_isready`, `mongosh ping`, `redis-cli ping`) rather than rely on `--wait`.

## Questions for the owner

1. **Scope of "all tests".** This ADR redoes the persistence layer (store, memory, evidence, notifier). Do the
   runtime, A2A, model-client and tool suites get the same treatment in a later ADR, or is it not wanted?
2. **A queued run per merge or the newest only.** Testing every merge to `main` (`queue: max`) costs the minutes of
   every merge and names the guilty commit; the newest-only default is cheaper and names a range. Chosen: newest only.
3. **A required check on the fix branch's pull request** (ruleset setting; unverified that a push run can satisfy it).
4. **A nightly deep run on `main`** at ten times the counts (the owner said `main` and `fix/tests/*`; a schedule on `main`
   fits, but it was not asked for). Not included.
5. **`workflow_dispatch` on any ref**, so an author can run the suite on a branch without opening `fix/tests/*`. Included
   as a convenience; remove if "only main and fix/tests/*" is meant strictly.
6. **The compose MongoDB version** (7) against CI's 5.0 and 8.0.

## Slice T1 built (2026-11-29)

Branch `fix/tests/store-reference-model`. Low tier (tests only; no runtime code changed). Not built here: T2 to T7.

### What exists

| Piece | Where |
|---|---|
| The model: `Model::apply`, `commit` (K1, version compare, reopen refusal, head and rows), `journal_put`, `push_commit`, `claim_candidates` | `crates/adam-store-testkit/src/model.rs:363`, `:749`, `:808`, `:856`, `:886` |
| The operation generator `op_strategy` (weights; blobs and sweeps only in `Mode::Sweep`; bodies only when `keeps_bodies`) | `crates/adam-store-testkit/src/properties.rs:126` |
| The runner `run` (seeds, shrinking, report) and `final_state` | `properties.rs:1229`, `:1120` |
| `store_properties!` (two tests: `store_agrees_with_the_model`, `store_agrees_with_the_model_across_purge_and_blobs`) | `properties.rs:1329` |
| The invocations (feature `stronger`, `required-features` on the test) | `crates/adam-store-{sqlite,postgres,mongodb}/tests/stronger_properties.rs`, `crates/adam-store-testkit/tests/stronger_properties.rs` (memory store) |

Deviations from the plan above:

* **`proptest` only, no `proptest-state-machine`.** A case is a `Vec<Op>` generated by proptest's `vec` strategy from a seed
  (`ChaCha`), shrunk by hand over the value tree (300 re-runs at most). The state machine crate is not in `Cargo.lock`.
* **Seeds.** Case 0 uses `ADAM_TEST_SEED` itself, so the seed in a failure replays as `ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1`.
  Default seed 1; `ADAM_TEST_SEED=random` takes the clock. Seeds are **per adapter**: the generator depends on the adapter's
  capabilities (`release_worker_leases`), so the same seed gives different sequences on SQLite and PostgreSQL.
* **No `Crash(n)` fork.** A lost acknowledgement is a commit followed by `Retry(n)` with the same write key, which the
  runner does. Failing the call itself (`FaultyStore`, the fork into two states) is T3.
* **Counts.** Defaults 32 cases of up to 20 operations; main 4096 and 80 (`ADAM_TEST_CASES`, `ADAM_TEST_MAX_OPS`).
* **No `proptest-regressions` file**: the replay is the seed.
* **The model's clock** starts one hour after the wall clock, so every wall stamp (`created_at`, an unscheduled run's
  `sched_at`, a push config "due at once") is earlier than every model instant. Claims among runs with equal wall
  `sched_at` are checked as "any valid choice" (the model adopts the adapter's); runs with a wake time are ordered exactly.
* **Timestamps.** `created_at` must not change, `updated_at` must not go back and not precede `created_at`; neither is compared with the model.
* `activity` and `list_runs` paging are not generated (`list_runs` is checked as a set with the order checked on the answer).

### Questions the trait documentation leaves open (recorded, not guessed)

1. A `BodyWrite` with `generation: None` against a head that is **stale** (a later commit passed no head): "the current head" is
   not defined for it. The adapters start a new generation of the store's choice. The generator only appends against a current
   head, and does not resend such a commit.
2. A resent append whose rows no longer start with the head's transcript (the head was compacted since): the memory store and
   SQLite keep different rows. Not generated; the precondition is in `BodyWrite`'s text.
3. The lease of a run that is not open (renew, claim of a `Done` run): not generated beyond what `claimed()` says.
4. `push_put` on an existing id: the new `next_attempt_at` is not stated; the model says "due at once" and all four adapters agree.
5. A superseded body generation is collected "after a grace" (one hour in the memory store and SQLite, which read the commit's
   wall clock): a sequence cannot observe it without a clock for the commit. Left for T3 (skew).

### The gate: every adapter at the main counts

`ADAM_TEST_SEED=20261129 ADAM_TEST_CASES=4096 ADAM_TEST_MAX_OPS=80`, debug build, both properties of an adapter in parallel
(PostgreSQL 18 and MongoDB local containers, one VM):

| Adapter | Operations per property | Time (main / sweep property) | Result |
|---|---|---|---|
| memory store | 166,851 | 74 s / 77 s | agrees |
| PostgreSQL | 166,550 | 207 s / 215 s | agrees |
| SQLite | 166,550 | 110 s / 111 s | agrees **only with the two shapes below left out** |
| MongoDB | 166,550 | 402 s / 675 s | agrees **only with the shapes below left out** |

### Adapter bugs found (not fixed; the properties stay red on them at the main counts)

1. **SQLite: `commit_run` on a run that does not exist, naming blobs, answers a backend error, not `NotFound`.** The blob
   references are inserted before the version compare and the foreign key refuses them
   (`crates/adam-store-sqlite/src/lib.rs`, `run_blob_put` before `commit_run`, about line 1137). Seed
   `13451840420757826178`, test `store_agrees_with_the_model_across_purge_and_blobs`, shrunk to 2 operations:
   `PutBlob(0)`, then `Commit { run: 0, blobs: [0] }` with no run created. Model: `NotFound`; adapter: `Backend`.
2. **MongoDB: a commit refused with `ConversationBusy` leaves its writes behind.** A re-opening commit (status runnable on a
   finished run whose conversation has another open run) writes its body rows and its blob references before the check and
   does not remove them, so a refused write changes the store (0094 decision 2, "a refused write changes nothing").
   Seed `5559924440583843957`, test `store_agrees_with_the_model`, shrunk to 4 operations: create a run in conversation c1,
   commit it `Done` with a first split, create a second run in c1, commit the first `Runnable` with an append of one row
   (refused `ConversationBusy`); `body_list` of the generation then holds a row 1 the head does not name. The blob form:
   seed `7960658991642528931`, sweep property, 6 operations: `PurgeBlobs` counts 0 where the model counts 1 (the refused
   commit's reference keeps the blob alive).

With a temporary filter that skips only those two shapes (commits to a missing run that name blobs; re-opening commits with a
body or blobs; not committed), SQLite and MongoDB agree at the counts above.

### Mutations (0094's lists, applied one at a time, then reverted)

512 cases of up to 40 operations from seed `20261129` unless noted; the seed is the one of the first failing case, the property
is the test that caught it first. Memory-store mutations are in `crates/adam-core/src/store/memory.rs` (not on 0094's list; they
show the properties catch the same rules in the reference adapter). SQLite and MongoDB runs had the temporary filter above.

| Mutation | Adapter | Property that catches it | Seed |
|---|---|---|---|
| `renew_lease`: the owner check removed | PostgreSQL | main | 11480505606623555795 |
| `renew_lease`: the expiry check removed | PostgreSQL | main | 4519690464137548109 |
| `release_lease`: the owner check removed | PostgreSQL | main | 9872897956946485617 |
| `commit_run`: the key compare replaced by true | PostgreSQL | sweep | 9872897956946485617 |
| `commit_run`: the key not stored | PostgreSQL | sweep | 16548333439187698874 |
| `journal_put`: not comparing the name | PostgreSQL | main | 7300364560803269514 |
| `sched_at`: a parked run gets its update time | PostgreSQL | main | 6258916863904352126 |
| `claim_due`: the pinned-owner clause removed | PostgreSQL | main, at 4096 x 80 (not caught at 512 x 40) | 17867461852241192308 |
| `claim_due`: the busy list ignored | PostgreSQL | main | 11353135465963600003 |
| `sched_at` of a runnable run ignores `wake_at` | SQLite | main | 7300364560803269514 |
| the journal trigger does not compare names | SQLite | main | 7828045503048922651 |
| the view always serves the head | SQLite | main | 9872897956946485617 |
| the claim ignores the pinned owner | SQLite | main | 2239458575522421826 |
| the claim does not exclude busy runs | SQLite | main | 174148747371564494 |
| `renew_lease`: the owner check removed | SQLite | main | 16302539139996630164 |
| `release_lease`: the owner check removed | SQLite | sweep | 7809448030406290655 |
| the create does not look for the id | SQLite | main | 2706947133459437838 |
| the key compare removed | MongoDB | main | 2941201993942467993 |
| the key not stored | MongoDB | main | 17089814747608607078 |
| the journal does not compare names | MongoDB | sweep | 17768390085291966925 |
| the key compare, `renew` owner and expiry, journal name, pinned owner, busy list | memory store | main or sweep | 17867461852241192308, 16302539139996630164, 17089814747608607078 , 7828045503048922651, 2239458575522421826, 174148747371564494 |

**Not caught, by design of T1** (no sequence of calls can observe them; they need T2 or T3):

* SQLite `version_step` trigger set to never fire: nothing in the API can move a version by other than 1 (defence in depth).
* Every lock mutation of 0094's lists (`FOR UPDATE` weakened or removed, `SKIP LOCKED` removed, the advisory lock of the memory
  port): they change interleavings, not sequential answers. T2.
* The body-slot trigger and the collection of the head's own generation: they act on a live attempt of another writer and on a
  grace of one hour of the commit's wall clock. T2 and T3.
* The blob digest trigger (upper-case hex): `BlobId` cannot be built from it.
* `memory_record` mutations: not a `Store` operation (T6).

### Left for T2 to T7

The races (T2), the fault sweep, the proxy, kills and skew (T3), the budgets (T4), the workflow, `tools/stronger-tests.sh` and the
issue automation (T5, built: [as built](#as-built-t5-2026-11-30)), the models of
`Memory`, `SiMemory` and `Evidence` (T6), `Load` for the existing race cases (T7). The two adapter bugs above need their fix
pull requests, on `fix/tests/*` branches; a regression case is the seed.

## Fix (2026-11-29): the refused commits

Branch `fix/tests/store-commit-refusals`, from the T1 branch. Tier **medium** (the behaviour of an adapter on a refusal; no public API, schema or contract changes; the answer SQLite gives is the one the trait already documents). The two bugs of T1 are fixed, and each has a regression case in the conformance suites, so every adapter must agree.

| Bug | Root cause | Fix | Regression (red before, green after) |
|---|---|---|---|
| SQLite: `commit_run` to a missing run that names blobs answered `Backend` | `run_blob_put` ran before the compare-and-set (`crates/adam-store-sqlite/src/lib.rs`, in `commit_run`), and the foreign key to the run refused it | the references are written after the compare-and-set, in the same `BEGIN IMMEDIATE` transaction; the miss path (`commit_miss`) answers `NotFound`, `Conflict` or the replay | `blob_a_commit_to_a_missing_run_records_no_reference` (SQLite red, the others green) |
| MongoDB: `ConversationBusy` left rows and references | the duplicate-key arm of the compare-and-set returned the error without the cleanup the lost-CAS arm runs | `undo_refused` on that arm and on any other error of the CAS; it removes the rows of the attempt's `writer` and **only the references this commit inserted** (`insert_run_blobs` now returns them) | `body_a_commit_refused_as_busy_writes_no_row`, `blob_a_commit_refused_as_busy_records_no_reference_and_drops_none` (MongoDB red, the others green) |

A third defect, found while fixing the second: the cleanup of a lost compare-and-set deleted **every** digest the commit named, unless the head named it, including a reference an earlier commit had made (a state that keeps no head names none). The sweep would then collect a blob a live run references. `insert_run_blobs` now reports which references it inserted and the cleanup removes only those; `blob_a_commit_refused_as_busy_records_no_reference_and_drops_none` pins it (the refused commit names a digest the run already held).

**The other refusal paths.** PostgreSQL: one SQL function call is one transaction; every refusal rolls back (the new cases pass unchanged). SQLite: a stale version with rows or references is rolled back with its transaction (the stale case is green before and after); a busy refusal likewise. MongoDB: a stale version, a missing run and an out-of-order row are decided from the commit context **before** the first write; the unstorable state and the version that cannot advance (`InvalidInput`) were decided **after** the rows, so the construction of the `$set` moved before them (not reachable through the trait with a real run, so no separate case). A lease lost is not a commit refusal: `commit_run` never touches the lease.

**Cost.** None on the success path: the order of the statements is unchanged for MongoDB, and SQLite runs the same statements in the other order. A refused MongoDB commit now runs the cleanup (one read of the head, one delete of the rows, one delete of the references: the same as a lost compare-and-set already did). No phase-D harness run was needed: the harnesses measure the success path, and its round trips are the same. The rows and references of a refused MongoDB commit are visible for the span between their insert and the cleanup, as a lost commit's always were; every reader ignores rows the head does not name, and the sweep keeps a blob alive for that span only.

**Left as it was.** Two commits of one run racing with the same digest, one of them inserting it and the other skipping it as present: if the inserter loses and cleans up, the winner's reference is gone. It needs a transaction MongoDB does not have; the winner's head names no digest only for a v4 run. Recorded for T2 (the races).

*Amended 2026-11-29 (T2):* the race above was closed in slice T2; see "Slice T2 built" below.


## Slice T2 built (2026-11-29)

Branch `fix/tests/store-races`, on `main` after #705 (the refused commits). The tests are the **low** tier; two adapter fixes, both MongoDB (the blob references; the version a refused append names), are **medium** (its own commit, the case is its regression). Not built here: the scheduler shim, the fault and skew cases (T3), the budgets (T4), the workflow (T5), `Memory` and `Evidence` models (T6), `Load` for the old race cases (T7).

### What exists

| Piece | Where |
|---|---|
| `Stores` (two handles over one database), `Load` (`ADAM_TEST_RACE_WORKERS` 32, `ADAM_TEST_RACE_ROUNDS` 20), `together` (a barrier, and 60 s per round: a deadlock fails) | `crates/adam-store-testkit/src/races.rs` |
| `store_races!(make)`: one test per case, `make: async fn() -> Option<Stores>` | `crates/adam-store-testkit/src/properties.rs` (end of file) |
| The invocations (feature `stronger`, `[[test]] stronger_races`) | `crates/adam-store-{postgres,mongodb,sqlite}/tests/stronger_races.rs`, `crates/adam-store-testkit/tests/stronger_races.rs` |

PostgreSQL and MongoDB build **two stores with a pool of four** (`PgConfig::pool(4)`, `max_pool_size = 4`), so a round of 32 workers has eight connections at most. Every case checks the answers (exactly one `Ok`, every loser a `Conflict` that names the version the winner reached) and then the stored state read through the other handle.

| Invariant | Case |
|---|---|
| one winner per version; the stored state is the winner's | `commits_have_one_winner_per_version` (three versions per round) |
| no lost write | `no_lost_write` (read, append, commit, reload on `Conflict`) |
| a write-key retry lands once | `a_write_key_retry_lands_once`, `a_replay_overlapping_its_original_applies_once` |
| a refused write changes nothing | `a_loser_leaves_no_body_rows` (a compaction race, then an append race; the next append is not poisoned), `a_loser_leaves_no_blob_reference_purge` (a digest per attempt: only the winner's survives a sweep) |
| blob references survive commit, refusal and purge | `a_shared_digest_survives_refusals_purge` (N commits naming one digest, then stale commits naming a digest the run holds) |
| a claim never hands a run to two workers | `a_claim_never_hands_a_run_to_two_workers`, `a_pinned_run_has_one_owner` |
| one holder per lease | `a_lease_has_one_holder` (claim; owner renew against other workers' release and renew; renew against takeover after expiry: exactly one of the two) |
| a busy conversation admits one open run | `a_busy_conversation_admits_one_open_run` (creates; a close against creates; two finished runs re-opening) |
| the journal keeps one entry per key | `the_journal_keeps_one_entry_per_key`, `the_journal_and_a_purge_race_leave_no_orphan_purge` |
| push claim exclusive, push commit one winner | `a_push_claim_is_exclusive`, `push_commits_have_one_winner` (also a replacement against a commit) |

Names with `purge` fall in the nextest group of the global sweeps; the libtest path takes `BLOB_SUITE`. A sweep skips a run another transaction holds (`purge_finished`: "the count may be short"), so the journal case purges again once the writers are gone.

### Bug found and fixed: MongoDB, a loser took the winner's blob reference (medium)

`a_shared_digest_survives_refusals_purge`, red on `main` after #705 on the first run (32 workers; two are enough): `_id = <run>:<digest>` made two attempts at one version naming one digest meet at one document. Attempt A inserts it, attempt B gets the duplicate key and skips it, B wins the compare-and-set, A loses and `undo_refused` deletes the document: B's head now has no reference and `purge_blobs` collects the blob. (#705 removed the older form of this, a loser deleting a reference an earlier commit made.)

Proposed fixes: (1) a reference per `(run, digest, attempt)`; (2) the cleanup conditional on the head (a v4 run's head names no digest, so it protects nothing); (3) the winner writes its references again after the compare-and-set (closes nothing: the loser's delete can still follow). Chosen: **(1)**, small and inside 0094's design (no transaction, the order rows, references, compare-and-set stays): `_id = <run>:<digest>:<attempt>` with a fresh `Uuid` per `commit_run` call, `insert_run_blobs` returns the `(_id, digest)` it wrote, `delete_loser` deletes those `_id`s except a digest the head names. Readers match on `run_id` and `digest`, never on the `_id`, so documents of the earlier form are read unchanged. Cost: a run that names one digest in several commits has several documents for it (a commit names only the digests it adds); the commit's statements are the same. With the old code the case fails 20 of 20; with the fix it passes on every soak run.

### Second finding: MongoDB, a `Conflict` that names the version it expected (medium, fixed)

`a_loser_leaves_no_body_rows` (the append race), red on about one run in five at 32 workers on the unfixed code: `Conflict { expected: 3, actual: 3 }`. Two attempts append at version 3 with different rows at one slot; A inserts first, B finds A's live row, answers `Conflict` and reads the version, which A has not moved yet. PostgreSQL, SQLite and the memory store serialise on the run and always name the winner's version (`expected + 1`); the trait says a `Conflict` is "another writer moved the run's version first". Every case asserts `actual == expected + 1` of a loser, and the assertion was **not** relaxed.

Proposed fixes: (1) wait for the version to move, with a timer (needs `tokio` as a runtime dependency of the adapter, which has it only for tests); (2) re-read the version a bounded number of round trips (no new dependency; chosen); (3) answer `expected + 1` (a guess: the other attempt may die). Implemented (2): `version_after_a_live_conflict` re-reads up to 200 times while the version is still `expected`; if the other attempt died, the answer is the version the run is at, which is true. The path is the rare one (a live foreign row). With it the case passes 40 of 40 single runs and 12 of 12 whole-binary runs on MongoDB.

### Mutations (each applied alone to the source, then reverted; `20` runs of nextest on the cases that failed in a first whole-binary run)

PostgreSQL, fresh table prefix per mutation. "Race" is a `store_races!` case, "gate" is an existing deterministic PostgreSQL case in `tests/concurrency.rs`, `tests/claim.rs` or `tests/purge.rs` (a second connection holds the lock, 0094's L1 table).

| Mutation | Caught by | n/20 |
|---|---|---|
| `commit_run`: the run lock removed | races `commits_have_one_winner_per_version`, `no_lost_write`, `a_write_key_retry_lands_once`, `a_loser_leaves_no_body_rows`, `a_loser_leaves_no_blob_reference_purge`, `a_shared_digest_survives_refusals_purge`, `a_busy_conversation_admits_one_open_run` (each) | 20 |
| `commit_run`: `FOR UPDATE` for `FOR NO KEY UPDATE` | gate `each_write_function_takes_the_weakest_lock_that_serialises_it` (no answer differs: a journal append waits longer) | 20 |
| `claim_due`: the row lock and `SKIP LOCKED` removed | races `a_claim_never_hands_a_run_to_two_workers`, `a_pinned_run_has_one_owner`, `a_lease_has_one_holder` (each) | 20 |
| `claim_due`: `SKIP LOCKED` removed, the lock kept | gates `a_claim_skips_a_run_another_claim_holds`, `a_run_claim_skips_a_row_another_transaction_holds`; **no race case**: a claim that waits returns the same rows | 20 |
| `journal_put`: `FOR KEY SHARE` removed | **nothing**: equivalent, the foreign-key check of the insert takes the same lock (2 whole runs, no failure) | 0 |
| `push_commit`: the row lock removed | races `push_commits_have_one_winner`; gates `a_push_commit_locks_its_row_first`, `push_commits_and_claims_have_one_winner` (each) | 20 |
| `push_claim_due`: the lock and `SKIP LOCKED` removed | race `a_push_claim_is_exclusive`; gates `a_push_claim_skips_a_row_another_transaction_holds`, `push_commits_and_claims_have_one_winner` (each) | 20 |
| `push_claim_due`: `SKIP LOCKED` removed | gate `a_push_claim_skips_a_row_another_transaction_holds` only | 20 |
| `purge_finished`: `SKIP LOCKED` removed | gate `a_purge_skips_a_run_another_transaction_holds` only | 20 |
| `gc_body`: the run lock removed | gate `gc_body_waits_for_the_run_row_lock` only | 20 |
| MongoDB `commit_run` as on `main` after #705 (reference `_id` per run and digest) | race `a_shared_digest_survives_refusals_purge` | 20 |

SQLite (`binary(stronger_races)`, one connection, so one writer at a time):

| Mutation | Result |
|---|---|
| `version_step` trigger never fires | not caught (0 of 2): the compare in the `UPDATE` already allows only +1; defence in depth |
| `body_slot` trigger removed | not caught (0 of 2): the version compare comes first in the one `BEGIN IMMEDIATE` transaction, so a loser never reaches an occupied slot; a **sequential** case (a commit at the current version with an explicit generation and another writer's message at an occupied slot, 0095's open question 2) would; not generated |
| the `gc_body` trigger collects the head's own generation | not caught (0 of 2): the trigger spares everything younger than an hour of the commit's clock; needs a clock for the commit (T3, skew) |

So the lock mutations T1 left uncaught are all caught, by a race case where the lock changes an answer and by a deterministic gate where it changes only who waits; the one unobservable lock (`journal_put`'s `FOR KEY SHARE`) is an equivalent mutant, and the two SQLite triggers and the head-generation collection need T3.

### Run times (debug build, one VM, the databases local)

The whole `stronger_races` binary of the four crates in one nextest run: about 25 s (PostgreSQL about 28 s alone, MongoDB about 15 s, SQLite about 3 s, the memory store under 1 s); ten soak runs in a row, no failure (table below).

### Deviations

* **`Stores` and `Load`, not `(DynStore, Load)`:** two instances need two handles. The case functions are `pub async fn name(stores: Stores, load: Load)`.
* **SQLite and the memory store have one handle** (`Stores::one`): SQLite refuses a second process on a file by a lock (0094 phase C), the memory store has no second process. SQLite still has 32 workers on its one connection.
* **The scheduler shim** (a seeded gate between calls for the memory store and SQLite) is not built: with one writer at a time the cases already hold on both; revisit with T3.
* **The PostgreSQL gates are not new**: 0094's existing cases hold the lock from a second connection and are the gate for every mutation a race cannot observe. They run in the ordinary PostgreSQL test run, not behind `stronger`.
* **A same-key duplicate that overlaps its original** may be answered `Ok` (the recorded record) or `Conflict` at the version the winner reached; `a_write_key_retry_lands_once` accepts both and requires one version step and one record among the `Ok`s.
* **Not tested, by contract:** a sweep against a commit that names a blob already past the cutoff (the documented window of `purge_finished`; no foreign key ties a reference to its blob).

### Left for T3 and later

The fault suite and skew (the grace of an hour, the body-slot trigger by a sequential case), the budgets, the workflow and CI (`stronger_races` is not in `.config/nextest.toml` or CI yet; the `purge` names are already in the sweep group), `Load` for the older race cases in the conformance suite (T7).

## Slice T3a built (2026-11-30)

Branch `fix/tests/fault-sweep`, on `main` at `15bdfa36`. **Low tier**: tests and testkit code only; no production code and no trait changed (`Store`, `Notifier` and the runtime are as they were), the mutations below were applied to the source and reverted. T3 is split, as the *Amended (2026-11-30)* note of the people page says: this is layer 1 of the fault suite, the skew and the lossy notifier; **T3b** (toxiproxy, the kills, MongoDB mid-commit) is not built.

### What exists

| Piece | Where |
|---|---|
| `FaultyStore::fail_nth(n, mode)`: fail the n-th call from now, any method, once; `total_calls()`, `struck()` and `Strike { call, method, mode, run }` | `crates/adam-store-testkit/src/fault.rs` |
| The sweep: `faults::run`, the canonical script, `Exec`'s recovery after an injected error (`compare`, `lost_claim`, `push_claim`, `check_runs`) | `crates/adam-store-testkit/src/properties/faults.rs`, `properties.rs` |
| Clock skew: `Skew` (six profiles), `Exec::clock`, `run_skewed`, two deterministic cases | `crates/adam-store-testkit/src/properties/skew.rs`, `properties.rs` |
| `store_faults!(make)` (ten tests) and the `stronger_faults` targets | `properties.rs`; `crates/adam-store-{testkit,sqlite,postgres,mongodb}/tests/stronger_faults.rs` |
| `LossyNotifier` and `Fault` (`None`, `DropAll`, `Drop { per_mille, seed }`, `Duplicate(n)`, `Delay(d)`), and six cases | `crates/adam-notify-testkit/src/lossy.rs`, `tests/lossy.rs` |

`Fail::Injected` is a new variant of the testkit's own `Fail` (model.rs); `Fail::of` maps `is_injected(error)` to it. The three binaries of nextest's `binary(~stronger_)` filter now include `stronger_faults`; the sweep that carries blobs has `purge` in its name, so it runs in the single-thread group of `.config/nextest.toml`.

### How the sweep decides

1. A script (`Vec<Op>`: the hand-written canonical one, then `ADAM_TEST_CASES` generated ones, at most 8 unless `ADAM_TEST_FAULT_SCRIPTS`, of half to all of `min(ADAM_TEST_MAX_OPS, 30)` operations) is run once through a `FaultyStore` with no fault. The run must agree with the model, and `total_calls()` is `K`, the number of store calls the operations make.
2. For `n` in `1..=K` and `Mode::{Before, After}` it is run again on fresh agent names with `fail_nth(n, mode)`. The error is recognised in `Exec::compare` (and in `claim`, `push_claim`): `Before` restores the model from a clone, `After` keeps what the model applied.
3. **Right after the fault**, before any retry, `check_runs` reads every run back (`load_run`, header and lease, `lease_until`, journal, push list, every body generation the model knows) and compares it with the model. That is where a torn state shows.
4. The call is made **again** and compared with the model's answer: a keyed commit answers the recorded record, an unkeyed one `Conflict`, a create `AlreadyExists`. That is "the next call works" and K1.
5. The script goes on, and the final state is compared as in the property.

A lost `claim_due` acknowledgement leased runs the caller never heard of: they are the runs whose header names `now + ttl` and the model does not, checked against the candidates (`limit.min(candidates)` runs, all candidates) and given to the model. A lost `push_claim_due` is not observable (a push lease is not in `PushRecord`), so the case's clock moves 61 s, past the longest ttl, and the leases it may have taken run out for the store and the model alike.

### The counts (debug build, one VM, databases local, seed 1, ADAM_TEST_REQUIRE_DB=1)

Default counts (`ADAM_TEST_CASES` 32 is capped at 8 generated scripts): the canonical script plus 8 generated, every call index in both modes.

| Adapter | Canonical: calls (Main / Sweep) | All 9 scripts: calls, faults (Main) | (Sweep) | Time (Main / Sweep / the binary) |
|---|---|---|---|---|
| memory store | 33 / 40 | 132, 264 | 135, 270 | 0.2 s / 0.2 s / 0.5 s |
| SQLite | 33 / 40 | 132, 264 | 135, 270 | 3.2 s / 4.4 s / 9.2 s |
| PostgreSQL 18 | 32 / 39 | 130, 260 | 138, 276 | 6.0 s / 8.1 s / 17.5 s |
| MongoDB | 32 / 39 | 130, 260 | 138, 276 | 21.0 s / 57.5 s / 88 s |

(The faults are twice the calls: the canonical script's 33 calls are 66 faults. `worker_leases` is on for the memory store and SQLite, whence the one call more.) A moderate run, `ADAM_TEST_SEED=20261130 ADAM_TEST_CASES=256 ADAM_TEST_MAX_OPS=60 ADAM_TEST_FAULT_SCRIPTS=40 ADAM_TEST_FAULT_MAX_OPS=60`, 41 scripts each, no divergence anywhere:

| Adapter | Main: calls, faults, time | Sweep: calls, faults, time | The six skew properties (256 cases, 7,613 operations each) |
|---|---|---|---|
| memory store | 1,718, 3,436, 57 s | 1,751, 3,502, 57 s | 0.5 s each |
| SQLite | 1,718, 3,436, 98 s | 1,751, 3,502, 100 s | 4 s each |
| PostgreSQL | 1,729, 3,458, 181 s | 1,733, 3,466, 191 s | 10 s each |
| MongoDB | 1,729, 3,458, 432 s | 1,733, 3,466, 687 s | 22 s each |

(The memory store and SQLite ran the canonical script with one more call, a `Retry` step that was then removed, see below: the numbers differ by at most one call per script.) The moderate run of MongoDB took 21 minutes in all, over the table's 20: the main job sets `ADAM_TEST_FAULT_SCRIPTS` (about 20 keeps MongoDB near 10 minutes) and does not rely on `ADAM_TEST_CASES=4096`, which this suite caps at `ADAM_TEST_FAULT_SCRIPTS` on purpose, since each script costs `2K` runs of itself.

**A real bug in a store: none.** Every adapter agrees with the model after every fault of every script above, and under every clock profile.

### The gate: a mutation per fault class, caught

Each applied alone to the source, the suite run, then `git checkout` of the file. Default counts unless said.

| Class | Mutation | Command | Caught by | What it printed |
|---|---|---|---|---|
| the write key not stored | memory store, `commit_run`: `slot.last_write_key = None` | `cargo test -p adam-store-testkit --features stronger --test stronger_faults` | the two sweep tests only (8 of 10 pass: the property at 32 cases does not see it; at 256 cases of 60 operations all six property runs do) | `fault: after (an acknowledgement lost) on call 5 of 33; it struck CommitRun about run ...; failing step 4 of 34` and `model: Ok(Rec(RunObs { ... version: 2 }))` against `adapter: Err(Conflict { ..., expected: 1, actual: 2 })`, with the replay line `ADAM_TEST_FAULT_SCRIPT=canonical ADAM_TEST_FAULT_CALL=5 ADAM_TEST_FAULT_MODE=after` |
| the same | SQLite `commit_run`: `opt_text(write_key.as_deref())` for `opt_text(None)` | `cargo test -p adam-store-sqlite --features stronger --test stronger_faults` | the two sweep tests (8 of 10 pass) | the same, call 5 of 33 |
| the same | PostgreSQL: `commit_run` binds no key (`write_key` is `None`) | `cargo test -p adam-store-postgres --features stronger --test stronger_faults -- store_survives` | the two sweep tests | call 5 of 32, `Conflict { expected: 1, actual: 2 }` |
| the same | MongoDB: the stored `last_write_key` is `Null` | `cargo test -p adam-store-mongodb --features stronger --test stronger_faults -- store_survives` | the two sweep tests | call 5 of 32, the same `Conflict` |
| a head without its body | memory store: the rows of a body are never written | the first command | 8 of 10: the sweep (the clean pass: `the script canonical disagrees with the model before any fault was injected`) and the six properties | the head names rows the store does not have |
| a torn state **after a fault** | the testkit's `FaultyStore::commit_run` applies the commit without its body when the fault is `After` (an adapter that dies between the head and the rows) | the first command, `-- store_survives` | the two sweep tests | `right after Strike { call: 5, method: CommitRun, mode: After, ... }, before any retry: final state: Load(...)`, the model's head names generation `...006`, the adapter's `generation: Null` |
| a lease renewal that ignores the owner | memory store, `renew_lease`: `Some((owner, until)) if owner == worker && *until > now` for `Some((_, until)) if *until > now` | the first command | the two deterministic skew cases (`the earlier owner no longer holds the lease`, `a no longer holds it`); at 256 cases of 60 operations all six property runs | |
| the caller's clock ignored | memory store, `claim_due`: a lease is free when `u <= now()` (the wall clock) for `u <= now` | the first command | `a_fast_clock_takes_a_lease_early_and_the_old_owner_is_refused` (`a worker whose clock is ahead takes the lease early`, left `0`, right `1`); at 256 cases of 60 operations all six property runs | |
| a notification treated as the truth | `crates/adam-runtime/src/worker.rs`, the idle `tokio::time::sleep(inner.cfg.poll_interval)` arm of the worker loop replaced by `std::future::pending()` | `cargo test -p adam-notify-testkit --test lossy` | `a_run_completes_with_every_signal_dropped` (`timed out waiting for done`, after 10 s); the other five pass, because they let some signal through | |

The first row is why the canonical script has **no `Retry` step**: with it, the mutation was caught by the clean pass, before any fault, and the evidence would have been the property's and not the sweep's. The deterministic skew cases are the ones that name the ADR's two rules; the property under a skew profile is the same property as T1 with other clocks, and finds the same bugs at the main counts.

### Clock skew, as built

No seam was needed and no trait changed. `claim_due`, `renew_lease` and `push_claim_due` already take the caller's `now` (0082), and the model takes it as an argument, so `Exec::clock(worker)` gives each of the three workers the model's instant plus an offset, and the model says what is allowed for any set of clocks. Profiles (`Skew::NAMES`): `equal`; `ahead` (0, +2 ttl, +1 h); `behind` (0, -2 ttl, -1 h); `spread` (-1 h, 0, +1 h); `a_step_back_of_two_ttl` (every clock steps back two ttl at operation 6); `a_jump_back_of_an_hour` (the second worker is an hour ahead until operation 6 and an hour behind after). A profile with a clock behind starts the model's clock two hours later (`Exec::new_at`), so that the earliest instant a worker reads is still after every wall-clock stamp (the premise the model's page gives); the sweeps keep the cutoff `Exec::cut` (the wall clock plus an hour), so `far` and not far mean what they did.

What it does **not** cover: the grace of one hour that `gc_body` of the memory store and SQLite's trigger read from the *commit's* wall clock. `gc_body` takes its `before` as an argument and the property covers that; the commit's own stamp is read inside the store and has no seam, so the T2 mutation "the `gc_body` trigger collects the head's own generation" is still not caught. A seam would be a change to the adapters (a clock passed to `commit_run`, or an injectable clock in the store), which is a design decision, not a test. Skew and faults are not combined in one run.

### The lossy notifier, as built

`LossyNotifier` wraps any `Notifier` and applies a `Fault` to what is published through it (the fault is kept in two atomics, not a lock: ADR 0101). `tests/lossy.rs`: two runtimes over the in-memory store (no server, always on) share one. `a_run_completes_with_every_signal_dropped`, `a_late_signal_still_wakes_the_worker` (a 300 ms delay, a 30 s poll: the run parks after at least 250 ms), `duplicated_signals_do_not_apply_a_step_twice` (five copies of each signal, two workers, eight runs: exactly two steps per run), `half_of_the_signals_lost_leaves_every_run_complete` (seeded, 12 runs, two workers), `a_cancel_with_every_signal_dropped_is_found_by_the_watch`, and the control `with_a_slow_poll_a_dropped_signal_leaves_the_run_waiting` (a 30 s poll and every signal dropped: no step runs in 700 ms, which proves the wrapper silences the notifier and the other cases mean what they say). Ten runs in a row, no failure. The tests assert that the fault bit (`dropped`, `duplicated`, `delayed`). A drop of every signal is the only fault that distinguishes polling from signals in the worker loop; the half-lost case passes without a poll because any signal that arrives wakes the worker for every due run (the wake is a watch per worker).

### Deviations and limits

* **`fail_nth`, not `fail_run_after_apply` per method.** The sweep needs "the n-th call, any method"; the existing per-method and per-run scripts cannot say that, so `FaultyStore` got one more rule. The old scripts are unchanged.
* **The retry is the testkit's, not the runtime's.** After a fault the sweep makes the same call again, as the runtime's loop does. The runtime's own handling of a lost acknowledgement (`commit_ack_lost_is_survived`, `store_outage_during_claim_is_survived`, ...) stays in `crates/adam-runtime/tests/runtime.rs`; the sweep proves the store half, which the table in 2 names.
* **Layer 1 cannot tear an atomic adapter.** The PostgreSQL function and SQLite's transaction are one statement or one transaction: a fault before or after the call leaves the state before or the state after. The sweep would show a torn state if there were one (the `FaultyStore` mutation above), and MongoDB's several commands are the case that can tear: a fault *between* them is T3b.
* **The push lease is not checked after a lost acknowledgement** (above). The run leases are.
* **The sweep's script is the same on every adapter**; a generated script's operations depend on the adapter's capabilities (`worker_leases`, bodies, blobs), as the property's do, so the seeds are per adapter.
* **Nothing is skipped or weakened**; `retries` is not touched; the new targets are named `stronger_faults`, so `binary(~stronger_)` picks them up. `tools/stronger-tests.sh` and `.github/workflows/stronger.yml` are not in this branch's base and were not created.

### Left for T3b and later

The proxy (reset on the request path, on the reply path, a timeout, a latency past the statement timeout) and the kills (a backend terminated, the server killed after acknowledged commits, a client process killed), MongoDB mid-commit, the pool numbers after a reset; a clock for the commit's wall stamp (the grace of `gc_body`); the sweep at main counts in `stronger.yml` (the workflow must pass `ADAM_TEST_FAULT_SCRIPTS`).

## Slice T4 built (2026-11-30)

Branch `fix/tests/statement-budgets`, on `main` after #727 (T3a). Proposed tier: **medium** (a test gate, a workflow job and a script change; no production code). The only
edit outside tests, docs and CI is `Cargo.toml` (`toml = "1"` as a dev-dependency of `adam-store-postgres`; already in `Cargo.lock` through `trybuild`, so the lock gains one
dependency line and no package).

### What is built

| File | What |
|---|---|
| `crates/adam-store-postgres/tests/budgets.toml` | per operation `statements` (exact), `max_ratio`, optional `requires = "memory"`; the reference is `load_run`. Where the ADR put it |
| `crates/adam-store-postgres/tests/stronger_budgets.rs` | the gate (target `stronger_budgets`, `required-features = ["stronger"]`, so `binary(~stronger_)` selects it) and five DB-free checker tests (an added or a removed statement is red; both passes must exceed for latency; an operation without a budget or a budget without an operation is red; a malformed file is refused) |
| `crates/adam-store-postgres/tests/b1/mod.rs` | the B1 workload of `baseline.rs`, moved unchanged into `run(url, n) -> Report` and shared by both targets; `baseline.rs` prints the same table as before |
| `.github/workflows/stronger.yml` | the job `budgets`; the issue job needs it and reports red when either job is red; the all-adapters leg names its adapters (`--only memory ...`) so it does not include the budgets |
| `tools/stronger-tests.sh` | `--only budgets`; `--quick` sets `ADAM_TEST_BUDGETS=statements`, `--full` `all`; `--only budgets` sets `ADAM_TEST_REQUIRE_PG_STAT=1`; the default selection includes the budgets but they skip without the module |
| `.config/nextest.toml` | `stronger_budgets` has `threads-required = "num-cpus"`: it runs alone, because `pg_stat_statements` counts the whole database |

### The rule as built

* Statements: the first pass and the second must both equal `statements`. Counting is B1's (`pg_stat_statements_reset()`, then `sum(calls)` of the database after one counted call, the module's own queries left out; `track = top`).
* Latency: `ratio = min(op) / min(load_run)` of **one** pass, `ADAM_B1_N` = 500 timed calls; two passes in one process, each operation's lower ratio counts; red only when both exceed `max_ratio`. p50 and p99 are printed and written to `b1.json` (`ADAM_B1_JSON`, default cargo's target tmp directory; the job uploads it as `b1-json`).
* Skips: no URL follows Rule 7 (`ADAM_TEST_REQUIRE_DB`); a server without the module skips with a message, and `ADAM_TEST_REQUIRE_PG_STAT=1` fails it. Evidence: `skipped: pg_stat_statements is not loaded: ...` against the compose server (port 55431), and the panic `... ADAM_TEST_REQUIRE_PG_STAT=1 forbids skipping` with the variable set.

### The numbers

Measured here, on a throwaway container of the pinned image (`postgres:18.7@sha256:64c8b0d3...`, `-c shared_preload_libraries=pg_stat_statements`), `ADAM_B1_N=500`, a shared 4 vCPU VM.

* **Statements: 1 for 40 of 41 operations** (the ADR's "1 for every PostgreSQL operation" holds), including the refusals, `commit_run` on a stale version and on a missing run (the function returns a status). The exception is **`journal_put: another name (non-determinism)`: 0**, the ADR's own case (the statement raises, so the server does not record it). The set is the 38 operations of `baseline.rs` plus the memory's three (`requires = "memory"`).
* **Ratios** (best of two, three runs; the budget is twice the highest of the three, rounded up to 0.5): reads near 1 (`load_head` 0.93, `run_header` 0.95, `lease_until` 0.81, budgets 2.0); `commit_run: headless` 3.4 to 4.8 (10.0); `commit_run: head and first body (8 rows)` 6.0 to 6.5 (13.5); `journal_put: a new entry` 3.2 to 3.6 (7.5); `claim_due` 6.5 to 6.9 (14.0); `put_blob` 2.3 to 2.8 (6.0); `purge_finished` 3.9 to 4.5 (9.5); `memory record` 3.9 to 4.7 (9.5); the outlier `journal_list` 13.1 to 14.4 (29.0; it returns every entry of the run). The ADR's phase F table (a quieter machine) reads 2.6 to 9.7 for the same operations. Every number is in `budgets.toml`.
* **Provisional.** These are local. The ADR records `max_ratio` from three clean runs of the job on the CI runner; the pull request that does so replaces the numbers (it may lower them; it never raises one to get a run through).

### The job

`budgets` starts the pinned image with `docker run` (the digest of the service containers, `-c shared_preload_libraries=pg_stat_statements -c pg_stat_statements.track=top`), waits on `pg_isready` over TCP (the image's init server listens on the socket only), runs `CREATE EXTENSION`, then `sh tools/stronger-tests.sh --full --only budgets` and writes the table to the job summary from `b1.json` (nextest hides a passing test's output, so the log carries no table on a green run; `NEXTEST_NO_CAPTURE=1` did not change that, as runs 46360460648 to 46376705934 show). Permissions are the workflow's (`contents: read`). Cost: a cold build of `adam-store-postgres` with the feature (the cache of the job is its own) plus about 2 minutes of measurement (two passes of 41 operations x 511 calls, 76 to 113 s here): about 8 to 12 minutes, in parallel with the legs, so the workflow's total stays under 45 minutes. The job's own `timeout-minutes` is 30.

### The gate's own evidence (an added statement fails)

A second statement in `PgStore::run_header` (`client.batch_execute("SELECT 1")` before the prepared one), the gate in `--quick` mode:

```sh
ADAM_TEST_BUDGETS=statements ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:55441/adam_test \
  cargo test -p adam-store-postgres --features stronger,memory --test stronger_budgets every_operation
# the performance budgets (crates/adam-store-postgres/tests/budgets.toml) are exceeded:
#   run_header: statements Some(2), budget 1 (exact; pass 1)
# test result: FAILED. 0 passed; 1 failed
```

Reverted (`git checkout` of `lib.rs`); the unmutated tree is green (`6 passed`, 113 s at full counts, 2 s in `--quick`).

### Deviations and limits

* **Calibrated on the CI runner (2026-11-30).** The first three clean runs of the `budgets` job (stronger.yml 46360460648,
  46364659173, 46372096744) agreed within about 10 % and gave budgets of twice the highest best-of-two, rounded up to
  0.5, never above the provisional local value (`claim_due` 14.0 to 7.0). The next run of the same code (46376705934)
  did not agree: `claim_due` read 6.5 against 7.0 (93 % of its budget; its second pass, 8.2, was over), and the writes
  ran up to twice the first three. Six more runs by hand (46386745773 to 46389799113, all green) ranged between. A budget
  that a green run uses 93 % of would have been a false red within a few runs, so the rule was applied again to **all
  ten** runs: twice the highest best-of-two, rounded up to 0.5, never above the provisional value, and never below the
  value it replaces. Most rose from the three-run values (`claim_due` 7.0 to 13.0, `commit_run: head and first body`
  6.0 to 10.0, `activity` 7.5 to 12.5); none is above the provisional local value, and an added statement is caught by the exact
  `statements` count, not by the ratio. The gate was not yet live, so no run was passed by raising a number; the
  evidence for each is the ten `b1.json` files. The statement counts agree in all ten.
* **Then five runs without a false red** at the final numbers, recorded in the pull request; the gate is met only when
  all five are green with no re-run.
* A latency ratio needs a quiet server: the job gives it one; locally, `threads-required` only keeps the other stronger suites off it, not another client of the same server.
* `pg_stat_statements` is global to the database: the gate's counts are valid only while nothing else runs there. The default local selection runs the budgets in nextest's exclusive slot after the others finish; `--only budgets` is the clean way.
* The compose server has no module; `dev/compose.stronger.yaml` of the ADR is not built (the one-line `docker run` is in `docs/how-to/testing.md`).
* SQLite, MongoDB and the Redis memory have no budgets yet (the ADR names `crates/<adapter>/tests/budgets.toml` for each; the statement counts of those adapters are command counts, and the harnesses of 0094 for them are `baseline.rs` in their crates).

### The skew cases are capped (2026-11-30, after #727)

The first `--full` run of T3a on GitHub (run 46353552745, its `fix/tests/fault-sweep` push) took 38 minutes for the
all-adapters leg against the job's 45: each of MongoDB's six skew properties ran over 420 s at 4096 cases, next to
the property itself (over 780 s for the purge case). `run_skewed` now reads `ADAM_TEST_SKEW_CASES`, else
`ADAM_TEST_CASES` capped at `MAX_SKEW_CASES` (1024) (`crates/adam-store-testkit/src/properties.rs`); `run`, the plain
property, keeps every case. Each skew mutation of T3a was caught at 256 cases, so 1024 keeps four times that margin.
