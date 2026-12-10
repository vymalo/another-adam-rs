# Testing

```sh
docker compose up -d --wait        # postgres, mongodb, redis and the mocks
export ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test
export ADAM_TEST_MONGODB_URI=mongodb://127.0.0.1:27017
export ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379
export ADAM_TEST_MOCK_OPENAI_URL=http://127.0.0.1:8081      # the root of the mock, no /v1
export ADAM_TEST_MOCK_GITHUB_URL=http://127.0.0.1:8082
cargo test --workspace
```

Each database suite is **skipped when its variable is unset**, so `cargo test` works with no databases (only the
in-memory store runs). The same holds for the two tests that check the real clients against the compose mocks
(`adam-model-responses/tests/wiremock_compose.rs`, `adam-code-host-github/tests/wiremock_compose.rs`, `adam-mcp/tests/wiremock_compose.rs`, which also reads `ADAM_TEST_MOCK_GITHUB_MCP_URL` and `ADAM_TEST_MOCK_IMAGE_MCP_URL`). Suites isolate
their cases by agent name, so they run in parallel on one shared database with no cleanup between runs.

**CI must not pass by skipping.** `ADAM_TEST_REQUIRE_DB=1` makes a suite whose variable is unset **fail**; CI sets
it in every job that has the databases. Gate a new database test with
`adam_core::testing::test_env("ADAM_TEST_...")`, which honours the flag.

## The stronger tests

The property and race suites of every store (ADR [0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md))
sit behind the cargo feature `stronger`, so a pull request does not build them. Run them before you push a change to a store, the
testkit or the runtime's commit and lease paths:

```sh
docker compose up -d --wait
export ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test
export ADAM_TEST_MONGODB_URI=mongodb://127.0.0.1:27017
export ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379
sh tools/stronger-tests.sh            # --quick, the default: 256 sequences, 20 race rounds
sh tools/stronger-tests.sh --full     # the counts `main` runs: 4096 sequences, 200 rounds
sh tools/stronger-tests.sh --deep     # the nightly run: 8192 sequences, 600 rounds, 32 fault scripts
sh tools/stronger-tests.sh --only postgres
sh tools/stronger-tests.sh --only redis
```

The script needs `cargo-nextest` and, for each adapter you select, its database variable (a missing one fails, it does not skip).
It picks a seed, prints it first, and prints the line that replays the run. `ADAM_TEST_SEED`, `ADAM_TEST_CASES`,
`ADAM_TEST_MAX_OPS`, `ADAM_TEST_RACE_ROUNDS` and `ADAM_TEST_RACE_WORKERS` override the mode.

### Which suite owns which invariant

The same invariant is held twice on purpose, at two sizes, and never a third time (ADR 0095, slice T7).

| Suite | Runs | Holds |
|---|---|---|
| `store_conformance!` (and the memory, evidence conformance macros) | every pull request, every adapter you write | the contract, one example per rule, with a small race for each concurrent rule (16 writers, or 8 or 4 workers, one round) |
| `store_races!`, `memory_races!`, `si_memory_races!`, `evidence_races!` | `stronger`: `main`, `fix/tests/**`, your machine | the same rules at `ADAM_TEST_RACE_WORKERS` workers (32) over `ADAM_TEST_RACE_ROUNDS` rounds, on two handles with fewer connections than workers |
| an adapter's own test (`tests/concurrency.rs` of PostgreSQL) | every pull request | what only that adapter has: its locks and its SQL |

The conformance races take the same knob as the stronger ones: `ADAM_TEST_RACE_WORKERS` replaces their worker count and
`ADAM_TEST_RACE_ROUNDS` repeats them, so `--quick`, `--full` and `--deep` scale them too. Unset, they cost what they always did.
A race that a `stronger` case already holds at a larger size is not written again as an adapter's own test.

### The memory ports

The three memory ports (`Memory`, `SiMemory`, `Evidence`) have the same two suites (ADR 0095, slice T6). A **model** of each port,
written from its contract, is played against the adapter on random sequences (three lessons per audience, three problems per
scope, four evidence records per scope, so a sequence meets every limit), and a **race** case per invariant starts 32 writers
on two handles of one store, with fewer connections than workers. The one that matters most: **an audience never serves more lessons
than its limit**, and the writers told they won are exactly the lessons served, on the in-process reference, PostgreSQL, MongoDB
and Redis. `--only memory` runs the in-process references and the in-folder L1; `--only postgres`, `--only mongodb` and
`--only redis` add their adapter's `Memory`. The testkit's own tests run the suites against adapters that check a limit after the write
or in a step of their own, and assert they fail. One folder belongs to one process: two `FolderSiMemory` over one directory can
exceed their limits.

### The performance budgets

`crates/adam-store-postgres/tests/budgets.toml` holds, for every PostgreSQL store operation, the **exact** number of statements the
server runs for one call and a **latency ratio** to `load_run`. The target `stronger_budgets` runs the B1 workload and fails with
the operation, the budget and the measure. Latency is read twice and the better pass counts; it is red only when both exceed the
ratio, and the p99 is printed, not gated. It needs a PostgreSQL with `pg_stat_statements` loaded, which the compose server lacks:

```sh
docker run -d --name pgstat -p 127.0.0.1:5433:5432 -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=adam_test \
  postgres:18.7@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328 \
  -c shared_preload_libraries=pg_stat_statements
ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5433/adam_test sh tools/stronger-tests.sh --only budgets   # --quick: statements only
```

Without the module the target **skips** with a message; `ADAM_TEST_REQUIRE_PG_STAT=1` (set by `--only budgets`) makes that a failure.
Nothing else may use that server while it measures. A budget changes only in a pull request that says why, and never rises to get
a run through.

### Faults on the wire and kills

The wire-fault and kill suites (`stronger_proxy_faults` and `stronger_kills` of the PostgreSQL and MongoDB stores) put a
[toxiproxy](https://github.com/Shopify/toxiproxy) between the store and its database, and kill the database itself. They are not in the
default selection, because they cut and restart a server: run them against **databases of their own**, never a shared one.

| Test | Fault | The state that must hold |
|---|---|---|
| `a_request_cut_...` | the connection is reset on the way to the server | the state before the call; the retry applies once |
| `a_reply_cut_...` | the connection dies on the way back: a lost acknowledgement | the state before or after, never a third; a retry with the write key changes nothing |
| `a_reply_cut_at_every_offset_of_a_commit_...` | the reply of one commit is cut at every 8 bytes, so MongoDB is cut between the commands of one commit | no head without its body, no blob without its commit |
| `a_journal_put_cut_..._leaves_no_entry` | the same, for a `journal_put` of a run that does not exist | no entry without its run; the retry answers `NotFound` |
| `a_stall_...`, `a_hung_connection_...` | the reply is held past a deadline of 300 ms, or swallowed and the connection closed | the state before or after; the next call works |
| `acknowledged_writes_survive_a_server_kill` | the database container is killed (`SIGKILL`) and started | every acknowledged write is there; a call while it is down fails with a retryable class |
| `a_killed_client_leaves_the_state_before_or_after` | a child process doing commits is killed (`SIGKILL`) | the last acknowledged version, or the one after, whole |
| PostgreSQL: `a_backend_terminated_...`, `a_statement_that_waits_past_the_statement_timeout_...` | `pg_terminate_backend` while a function waits on a lock held by the test; the lock held past `statement_timeout` | the state before; a retryable error; the pool works again |

```sh
docker compose --profile faults up -d --wait          # toxiproxy beside the databases
export ADAM_TEST_TOXIPROXY_URL=http://127.0.0.1:8474
export ADAM_TEST_POSTGRES_UPSTREAM=postgres:5432 ADAM_TEST_MONGODB_UPSTREAM=mongodb:27017   # as toxiproxy sees them
export ADAM_TEST_POSTGRES_CONTAINER=$(docker compose ps -q postgres) ADAM_TEST_MONGODB_CONTAINER=$(docker compose ps -q mongodb)
sh tools/stronger-tests.sh --only faults
```

The tests make their proxies over the toxiproxy API (PostgreSQL on port 15432, MongoDB on 17017: `ADAM_TEST_POSTGRES_PROXY_PORT`,
`ADAM_TEST_MONGODB_PROXY_PORT`) and connect to the database's host on that port. Without `ADAM_TEST_TOXIPROXY_URL` a test skips;
`ADAM_TEST_REQUIRE_TOXIPROXY=1` (set by `--only faults`) makes a missing toxiproxy or container a failure. `ADAM_TEST_CONTAINER_CLI` picks
`docker` or `podman`. The sweeps run the canonical script and `ADAM_TEST_PROXY_SCRIPTS` generated ones (default 2). The stores have no
deadline of their own on a stalled connection; the stall tests give the call one (300 ms) and drop it when it passes.

CI runs the same script in the workflow `stronger.yml` on every push to `main` and to a `fix/tests/<name>` branch (not on pull
requests, and not for a docs-only push), or by hand; its job `budgets` starts the PostgreSQL with the module itself, and its job `faults` starts a PostgreSQL, a MongoDB and a toxiproxy with `docker run`. A red `main` opens one issue, "the stronger tests are red on main", with the run,
the seed and the commits since the last green run; a green run closes it. Fix it on a `fix/tests/<name>` branch: every push to it
runs the whole suite, and the pull request merges when that run is green. A case is never skipped, retried or quarantined.

## What the store suite covers

49 cases: exact JSON round trip (unicode, `i64` bounds, floats, special keys), CAS conflicts, 16-way concurrent
commits with one winner, journal ordering, first-writer-wins and 16-way races, non-determinism detection, due
rules, agent filtering and limits, busy runs left unclaimed, 8 workers claiming 60 runs with no double lease,
lease expiry and takeover, renew and release, pinned claims (an owned run never goes to another worker, 4 workers
racing), one open run per conversation including a 16-way race, listing and counting (scoped, ordered, keyset
pages, filters), push configurations, and purging.

The worker-lease suite (`worker_leases_conformance!`) adds three cases for a store that implements
`release_worker_leases`: every run lease the worker holds goes and its runs are claimable at once,
and its owner is not cleared; another worker's lease is untouched; and a lease the owner does not
hold survives the owner's sweep. The method is defaulted to a no-op, so the
suite is separate from the required `store_conformance!`.

The write cost of a transcript-shaped run is measured **and asserted**: `counting::measure_transcript_write`
commits a 10 KB message 50 times through `CountingStore` in the contract shape (the tombstone, a head and the
body delta); `transcript_measurement!` emits the `measure_the_transcript_write` test in each adapter's test
file, which prints the bytes and asserts the S0 bound (under `50 × 20 KB` in all, under `20 KB` per commit),
and `dev/p2-measure.sh` quotes the disk side. The before/after numbers are in
[ADR 0055](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0055-a-runs-state-is-a-head-and-an-append-only-transcript.md).

## Adding a backend

Implement `Store` and add one line: `adam_store_testkit::store_conformance!(make_store);`. Add
`adam_store_testkit::blob_conformance!(make_store);` when it keeps blobs, and
`adam_store_testkit::body_conformance!(make_store);` when it keeps bodies. Add
`adam_store_testkit::worker_leases_conformance!(make_store);` when it implements `release_worker_leases`, which
defaults to a no-op. A new `Notifier` runs
`adam_notify_testkit::notifier_conformance!(make_pair);` (the Postgres one needs `ADAM_TEST_POSTGRES_URL`, a
superuser, for its reconnect test). See [Store adapters](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#adding-a-backend).

:::

## Live probe

`dev/live-probe.sh` checks that each model wire still works end to end against a real model. It starts `adam-agent` on
`dev/agents/probe/agent` for each target and asks it over A2A for three turns:

| Turn | Passes when |
|---|---|
| text | the task completes with a non-empty answer |
| tool | the model calls `plan_work`, adam runs it, and the model answers (two model calls) |
| image | a small PNG goes in and the task completes (only for a target that can see) |

On every turn adam's usage report (`usage/v1`) must be present with non-zero tokens. The probe checks the format, not the
model: whether a model names the colour is a note, not a failure. Anthropic's endpoint is a request format, so a model behind
an Anthropic-format proxy is a target too.

| Variable | Meaning | Default |
|---|---|---|
| `PROBE_ANTHROPIC_KEY` | the key; unset skips the target | none |
| `PROBE_ANTHROPIC_URL`, `PROBE_ANTHROPIC_MODEL` | the endpoint and model | `https://api.anthropic.com`, `claude-haiku-5-5` |
| `PROBE_OPENAI_URL`, `PROBE_OPENAI_MODEL` | an OpenAI-compatible server (llama.cpp), with its `/v1`; either unset skips the target | none |
| `PROBE_OPENAI_KEY` | its `--api-key`, if it has one | none |
| `PROBE_OPENAI_VISION_MODEL` | the model for the image turn; unset skips that turn | none |
| `PROBE_OPENAI_WIRE` | `chat`, `responses` or both, comma-separated: each is its own run | `chat` |

Unverified (2026-12-03): the default Anthropic model id, and that llama.cpp serves tool calls, images and `/v1/responses` as the probe sends them (which is why `chat` is the default wire); the first real run settles it.

Keys stay in the environment: the script never prints them or writes them to a file, and the agent it starts gets them in its
own environment only. Each run is four model calls a target with all three turns (text 1, tool 2, image 1; three without the image turn) with a few hundred tokens each, so a run costs cents.

Offline, point it at the compose mock (`docker compose up -d --wait mock-openai`, then
`PROBE_ANTHROPIC_URL=http://127.0.0.1:8081 PROBE_ANTHROPIC_KEY=mock PROBE_OPENAI_URL=http://127.0.0.1:8081/v1 PROBE_OPENAI_WIRE=chat,responses`
and `mock-probe` for every model variable); it is green with no key and no network. The workflow `live-probe.yml` runs it
weekly and by hand, on `main` only, from the repository secrets `ADAM_PROBE_ANTHROPIC_KEY` and `ADAM_PROBE_OPENAI_KEY` and the
variables `ADAM_PROBE_OPENAI_URL`, `ADAM_PROBE_OPENAI_MODEL` and `ADAM_PROBE_OPENAI_VISION_MODEL`; a target without them is
skipped and the step summary says so. Agent page: [commands](../../.agents/docs/reference/commands.md#the-live-probe).

## Other checks

| Check | Command |
|---|---|
| chart render guarantees | `sh deploy/coder/tests/render-check.sh` (also kubeconform and golden renders in CI), `sh deploy/coder/tests/bump-tag-test.sh` |
| image smoke tests | `sh docker/coder/test/container-smoke.sh <image>`, `sh docker/coder/test/agent-smoke.sh <image>`; with `EXPECT_REVISION=<commit>` (the image's `ADAM_BUILD_REVISION`) they also check the card's version and `build/v1`. Both start the image twice and run `docker/coder/test/http-smoke.sh` on each start: with the defaults (`EXPECT_STANDARD=false`) it checks that the card lists no interface and that the standard bindings, `/docs` and `/openapi.json` are not served; with `A2A_BINDINGS=standard` and `A2A_DOCS=true` (`EXPECT_STANDARD=true`) it checks the card's two interfaces, that `/docs` and `/openapi.json` are public, that both bindings need the token and a task completes. `docker/agent/test/smoke.sh` does the same for the agent image |
| shell scripts | `shellcheck deploy/coder/bump-tag.sh deploy/coder/tests/*.sh docker/coder/test/*.sh dev/*.sh` |
| the transcript write measurement | `cargo test -p adam-store-testkit -p adam-store-postgres -p adam-store-mongodb measure_the_transcript_write -- --exact --nocapture` prints one `p2-measure:` line per adapter and asserts the S0 bound (under `50 × 20 KB` in all, under `20 KB` per commit); the before/after numbers are in [ADR 0055](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0055-a-runs-state-is-a-head-and-an-append-only-transcript.md) |
| what a transcript-shaped run costs | `ADAM_TEST_POSTGRES_URL=... ADAM_TEST_MONGODB_URI=... sh dev/p2-measure.sh` runs the 50-commit measurement against the stack and prints `pg_relation_size`/`pg_total_relation_size` of `runs` and `body`, the `pg_stat_wal` delta, `collStats` storage sizes and the WiredTiger block-manager and log deltas; a store whose variable is unset is skipped, so it is a no-op without the databases. Use a fresh database for absolute sizes |
| a model mock's streamed twin | `cargo test -p adam-model-responses --test wiremock_compose` (plays every script both ways) |

Two worktrees can run the stack at once: each gets its own compose project, but the host ports are shared, so override them for the second ([Two stacks side by side](run-locally.md#two-stacks-side-by-side)).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/testing.md):

- [The commands CI runs](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/testing.md#the-commands-ci-runs)
- [End-to-end scenarios](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/testing.md#end-to-end-scenarios)
