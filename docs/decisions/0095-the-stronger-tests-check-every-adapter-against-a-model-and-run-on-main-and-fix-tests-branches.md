# 0095. The stronger tests check every adapter against one model, and run on `main` and `fix/tests/*`, not on every pull request

Status: **Accepted** (2026-11-29). It carries out [0094](0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
decision 5c, which reserved this number, and checks the invariants of 0094 decision 2. The owner decided on 2026-11-29:

> *"We need to redo all tests but stronger. And for that, we need somewhat optimisation first: less operation shall stay in code; Postgres can do procedures, queues… I want the adapters to be improved and speeded up before we renew all tests."*
>
> Asked which kinds of tests: *"Property-based, Concurrency, Fault injection, Performance budgets, Most of these tests should run only on the main and “fix/tests/*” branches and not on each PR. If red on main, a fix PR is opened and tested then merged. While developing, you shall test locally first"*
>
> *"I was thinking about queuing write operations to avoid errors or ordering. I come from financial sector and we need to ensure no missing or wrong information due to race conditions right ?"*

The evidence (the code each suite builds on, the numbers a budget starts from, the third-party facts and their sources,
the proofs per slice) is the agent page: [0095, the evidence](../../.agents/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md).

## Answer

Four suites, one model. A small pure **reference model** of the `Store` contract is written once; every adapter
(memory, SQLite, PostgreSQL, MongoDB) must agree with it. Around it: **property** tests (random sequences, retries and
crashes), **concurrency** tests (N workers racing on each invariant of 0094), **fault injection** (drops, kills, lost
acknowledgements, clock skew) and **performance budgets** (statements and latency per operation). They run on `main` and on
`fix/tests/*` branches only. The contract suites (`store_conformance!` and its siblings) stay on every pull request.
An author runs the stronger suites **locally first**, with one command.

The owner's financial question gets this answer: the database already serializes writes (0094 decision 2); these suites
are the **proof** that no write is lost, applied twice or reordered, for every adapter and for the pgmq path too, so the
queue is judged by the same evidence as the built-in path.

## Context

Today a store is proved by `store_conformance!`: about fifty hand-written cases, each an example. Six of them race a few
tasks once. Nothing checks a long random sequence, a lost acknowledgement at every call, a killed connection, a skewed
clock or a latency budget; the B1 numbers of 0094 are a manual measurement, and the one-statement gate cannot run in CI
because the CI PostgreSQL has no `pg_stat_statements`. Rule 7 of `CLAUDE.md` and the coverage gate catch a skipped or
untested line, not a wrong interleaving.

## Decision

### 1. Four kinds

| Kind | What it checks | How it fails | Budget (main) | Budget (local) |
|---|---|---|---|---|
| **Property** | the adapter agrees with the model after any random sequence of operations, including retries (same write key) and crashes (an ambiguous outcome) | a minimal sequence, shrunk, with its seed | 4096 sequences of 1 to 80 operations per adapter, 15 min | 256 (`--quick`: 32) |
| **Concurrency** | each invariant of 0094 decision 2 under N racing workers, on real servers | the invariant broken, with the round and the seed | 200 rounds of N = 2, 8 and 32 per case, 10 min | 20 rounds of N = 8 |
| **Fault** | after each injected fault, the store holds a state the model allows and the next call works | the fault, the call index and the state found | every call index times every mode, 20 min | the same, one adapter |
| **Performance** | statements (exact) and latency (a ratio) per operation stay inside `budgets.toml` | the operation, the budget, the measure | one run of the B1 harnesses, 10 min | `--quick`: statements only |

* **Property.** The model is a few hundred lines of plain Rust, built from the `Store` trait's contract and **not** from
  `MemoryStore`, which is an adapter under test like the others. Sequences are generated, run against the model and the
  adapter, and compared after every step (the answers) and at the end (the whole state). Shrinking is proptest's. Each
  case uses a fresh agent name, so cases share a database without cleanup (as the conformance suites do). The model's
  clock is part of the sequence (an `Advance` step), and the caller's clock is an argument of the store (0082), so a
  sequence is **fully deterministic**: a seed replays it exactly. Operations that sweep the whole database (`purge_*`,
  blobs) run in their own serialized property, in the existing single-thread test group.
* **Concurrency.** The in-process stores are one lock, so their races are cheap and run with a seeded scheduler shim
  (a wrapper that yields at seeded points between calls). Real servers are raced with a barrier and repeated. PostgreSQL
  also gets **deterministic gates**: a second connection holds the row lock, and the test proves the call waits, then
  releases it. Cases run with more workers than the pool has connections, and with two store instances, as two processes would.
  `loom` is **not** adopted for the stores (it models threads and atomics, not a server or an async runtime); it stays
  available for any lock-free structure the runtime may add.
* **Fault.** Three layers. (1) A store wrapper that fails the n-th call, before or after it applies (it exists):
  swept over **every** call index of a scripted run, it proves the runtime's retries. (2) A **proxy** between the
  adapter and a real server (toxiproxy): a reset on the request path is a request lost, a reset on the reply path is a
  **lost acknowledgement**, a timeout and a latency over the statement timeout are a stall. (3) **Kills**: a server
  backend terminated while a function waits on a lock, the server killed after acknowledged commits (they must survive),
  and a client process killed mid-commit. **Clock skew** is a skew of `now` between workers (ahead, behind, equal, jumping back).
* **Performance.** The B1 harnesses become gates. **Statements per operation are exact** (1 on PostgreSQL, the command
  counts of the other adapters). **Latency is a ratio**, never an absolute: the minimum over N calls of an operation,
  divided by the minimum of a reference read (`load_run`) measured in the same job on the same database. A run is read
  twice and the better one counts; a budget is red only when both exceed it. The p99 is reported, not gated. The job
  starts PostgreSQL with `pg_stat_statements` loaded, which a CI service container cannot do.

### 2. What must hold after each fault

| Fault | Must hold |
|---|---|
| a request lost (never applied) | the state is the one before; a retry applies once |
| an acknowledgement lost (applied) | the state is the one after; a retry with the same write key returns the recorded result and changes nothing (K1) |
| a stall past the timeout, a killed backend | one of the two states above, never a torn one (a head without its body, a blob without its reference); the pool recovers |
| the server killed after acknowledged writes | every acknowledged write is there (no lost write) |
| a client killed mid-commit | the state is the one before or the one after |
| a skewed clock | no lost write, no double apply, one open run, a refused write changes nothing. A worker whose clock runs ahead may take a lease early; the store still has **one owner row**, and the earlier owner's next commit is refused by the version |
| a dropped, duplicated or late notification | the run progresses by polling (Rule 5) |

### 3. Where they run

| Where | What |
|---|---|
| a pull request | unchanged: `store_conformance!` and the rest of `ci.yml`. The stronger code is not built (a cargo feature, `stronger`) |
| `main` (every push) | the workflow `stronger.yml`: property, concurrency, fault, performance, against the compose images' versions |
| `fix/tests/*` (every push) | the same workflow |
| a developer's machine | `sh tools/stronger-tests.sh` (`--quick`, the default, `--full`); it starts the compose stack (`docker compose` or `podman compose`), builds with the feature and runs the suites |

The workflow's total time stays under **45 minutes** (the legs run in parallel, each with its own limit), and docs-only
pushes are skipped. A push to `main` replaces a *pending* run of an earlier push (GitHub's rule, 0084): the run that
completes tests the newest commit, and its issue names the commits since the last green one.

```mermaid
flowchart LR
    L["Local: stronger-tests.sh"] --> PR["Pull request: conformance only"]
    PR -->|merge| M["main: stronger.yml"]
    M -->|green| OK["Close the issue if open"]
    M -->|red| I["Open or comment one issue: seeds, run link"]
    I --> F["fix/tests/name: a fix PR"]
    F -->|"push runs stronger.yml"| G{"Green?"}
    G -->|no| F
    G -->|yes| MG["Merge into main"]
    MG --> M
```

### 4. Red on `main`

1. The job **opens one issue** (deduplicated by title, as the coverage job does) with the run link, the failing
   case, its seed and the commits since the last green run, and comments on it for each further red run. A green run closes it.
2. Someone opens a branch `fix/tests/<name>` and a pull request. Every push to the branch runs the **whole** suite.
   The pull request merges when that run is green.
3. The fix carries a **regression case**: the failing seed is committed (proptest's regression file) and, where the
   failure was a race, a deterministic gated case is added.
4. **Never quarantine, skip or retry.** `retries = 0`. A flaky test is a bug in the test: it is made deterministic in
   the fix. A budget is changed only by a pull request that says why, and a budget never rises to get a run through.

### 5. Redoing the existing tests

| Suite today | Becomes |
|---|---|
| `store_conformance!` and `blob_`, `body_`, `activity_`, `worker_leases_`, `pool_stats_` conformance | **stay**, on every pull request: they are the contract, one example per rule |
| the six race cases inside `store_conformance!` | **stay** as the smoke test; their body becomes a function of `Load { workers, rounds }`, and the concurrency suite calls the same function with the large load |
| `FaultyStore`, `CountingStore` | **stay** and are used by the new suites (the fault sweep, the statement gate) |
| `memory_conformance!`, `si_memory_conformance!`, `evidence_conformance!` | **stay**; their sixteen-writers cases take a `Load` the same way; a **model** for each port joins them |
| the B1 harnesses and `ADAM_B1_ASSERT` | **become** the performance gate |
| `proptest!` blocks in other crates (parsers, codecs) | **stay** on every pull request: they are cheap unit properties |
| the runtime, agent, A2A, model and tool suites | **unchanged by this ADR**: the stronger treatment of the persistence layer comes first; the others are for a later decision |

### 6. Slices

| Slice | What | Proof |
|---|---|---|
| T1 | the reference model, the operation generator and `store_properties!`; seeds printed and replayable | every adapter agrees with the model at the main counts; each mutation of 0094's list is caught |
| T5 | `stronger.yml`, `tools/stronger-tests.sh`, the feature, the issue automation | a dry run on a `fix/tests/` branch; a red branch opens the issue, a green one closes it |
| T2 | `store_races!`: a case per invariant, the gates, two instances, more workers than connections | each deleted lock or compare is caught on every run of the job (20 of 20) |
| T3a | the fault sweep (layer 1), the clock skew, the lossy notifier: nothing that needs new infrastructure | a mutation per fault class (the write key not stored, a head without its body) is caught |
| T3b | the proxy (toxiproxy) and the kill harnesses (layers 2 and 3), which need the compose profile `faults` | a reset on the reply path, a killed backend and a killed server are survived, with the state the table in 2 allows |
| T4 | `budgets.toml`, the gate, the job with `pg_stat_statements` | an added statement fails; five runs on the CI runner, no false red |
| T6 | the same for `Memory`, `SiMemory` and `Evidence` | the audience limit under 32 writers on every adapter; the model catches a limit checked after the write |
| T7 | the existing race cases take `Load`; duplicates go; the guides are updated | the stronger suite is green twice on `main` |

T1 starts only after the pull request of 0094 has merged: the model must agree with the write key and the order rules built there.

*Amended (2026-11-30):* slice T3 is split into **T3a** and **T3b**, because the fault layers do not cost the same. T3a is
what needs no new infrastructure: the sweep of the wrapper (layer 1: every call index in both modes, with the state compared
with the model after each), the clock skew (no seam was needed: the caller's clock is already an argument of the store) and the
lossy notifier. T3b is the proxy (layer 2) and the kills (layer 3), which need the compose profile `faults`, toxiproxy and
containers a test can kill. The table in 2, the three layers in 1 and the rest of this decision stand. The evidence of T3a is in
[the agent page](../../.agents/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md#slice-t3a-built-2026-11-30).

## Consequences

- **A wrong interleaving is found by the machine**, with a seed, instead of by a customer. That is the owner's financial-grade standard.
- **A pull request is no slower**: the stronger code is not even compiled there.
- **A bug can reach `main` before the suite sees it.** The owner chose this; the red-main loop and the local run are the price. A pull request that touches a store, the testkit or the runtime's commit and lease paths should state that the local run passed.
- **A new required piece in CI**: a PostgreSQL started by the job (not a service container), a proxy, and about 40 runner-minutes per push to `main`.
- **A model is a second copy of the contract**, and can be wrong. Its guard is that every adapter, written independently, must agree with it, and that it is read in review like a spec.
- **Budgets need care**: a ratio hides a slowdown of the reference read itself; the statement count does not.

## Alternatives rejected

- **Every pull request runs everything.** Rejected by the owner, and it would put 40 minutes on every change.
- **Sampling** (a random subset of the suites per pull request). A red that depends on which subset ran is not a signal.
- **Mocking the database** (the proxy is real, the faults are on a real server). A mock proves the caller, not the adapter; the wrapper still does that where it is enough.
- **`loom` for the stores.** It cannot model a server or an async runtime.
- **Absolute latency limits.** A shared runner moves a latency by 2x between two runs of the same code; a ratio to a reference read does not.
- **Retrying a red run until green.** It hides the race the suite exists to find.

## Amended 2026-11-30: T5 built

`stronger.yml`, `tools/stronger-tests.sh`, the nextest profile `stronger` and the issue job exist. The workflow runs on `main`, on `fix/tests/**` and by hand, and runs
what exists today (the property and race suites of the four adapters; faults, budgets and Redis follow with T3, T4 and T6). A push to `fix/tests/**` cancels the
run it supersedes; `main` is not cancelled while running. The issue is opened and closed by `main`'s runs (and by a manual run that asks for it, to try the loop on a branch), not by a `fix/tests/**` push.

## Amended 2026-11-30: T4 built

`crates/adam-store-postgres/tests/budgets.toml`, the target `stronger_budgets` and the job `budgets` of `stronger.yml` exist. Three departures from the text above, none of
them in what is gated. The budget names the exact count `statements`, not `max_statements`: a count above or below it is red (an operation that got cheaper changes its
budget in the same pull request), and a call that fails by design reads `0`, because the server does not record a failed statement. The job `budgets` is a job of its own
beside the legs, not a step of the all-adapters leg: the gate counts every statement the server runs, so nothing else may use that PostgreSQL, and the leg already takes half
an hour. Its `max_ratio` values are twice the highest best-of-two of three clean runs of the CI runner, rounded up to 0.5 and never above the first,
local values; the same pull request records the three runs and five more without a false red. The gate is for the PostgreSQL store; SQLite, MongoDB and the Redis memory follow with their own `budgets.toml`.
