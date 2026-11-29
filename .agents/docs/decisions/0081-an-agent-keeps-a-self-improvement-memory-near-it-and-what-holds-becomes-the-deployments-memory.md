# 0081: the evidence

For people: [0081. An agent keeps a self-improvement memory near it](../../../docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md),
which states the decision. This page holds what it was checked against (*verified 2026-11-27 at `5d2ffc00`*), the
paper, the code index, the proposals for a memory protocol, the details the page for people leaves out, and how to
check a slice.

**Amended 2026-11-29.** `MEMORY_URL` now takes `redis://` and `rediss://` in `adam-agent` and `adam-coder` (`MemoryStore::Redis`, the `adam-memory-redis` adapter, scope the agent's name).

**Amended 2026-11-29, M5: the outcome observer is built.** Decision 7 as built: `SiMemoryHandle::with_outcomes()` (`crates/adam-llm-agent/src/si_memory.rs`) asks for it, `outcome_observer()` returns the plugin `SiOutcomeObserver` (`crates/adam-llm-agent/src/si_observer.rs`), and the assembly puts it in the **root's** hooks after the file's plugins and declares `si.check` on the agent (`crates/adam-assembly/src/assembly.rs`, `Node::outcome_observer` in `def.rs`; a tool may emit only what it or the agent declares, so a plugin's own declaration is not enough). It is not in `AgentInfo::plugins` and a subagent does not inherit it. `adam-coder` asks for it in `with_si_memory` (`bin/adam-coder/src/si_memory.rs`) and `run_checks` reports each check it ran with `emit_check_outcome(ctx, passed, preexisting)` (`bin/adam-coder/src/tools/checks.rs`, after the notes are saved); `adam-agent` has no check tool and does not ask. **The signals, exactly:** (1) an attempt is *armed* when the observer reads the `tool.completed` of its `si_record` (the tracker is fed by `SiRecord`, which keeps the scope with the caller: an event does not carry it); (2) the next `si.check` of **the same run** stamps every armed attempt, through `SiMemory::observe` and the attempt id `AttemptId::for_call` built at record time: `passed` is `Outcome::Success`, a failed check is `Outcome::Failure`, a failed check with `preexisting` stamps nothing (it fails on the base too: not the attempt's); (3) the text is fixed (`the run's check passed|failed after this attempt`), so nothing the run or the model wrote reaches it. Nothing else stamps: the model's closing words, a tool's output text, the end of the run. **Deviation, 2026-11-29:** decision 7 and the Details table name `run.ended` as a stamping event. Stamping a failure at the end of a failed run would blame an attempt for the platform's failures, and a success at the end of a done run is the model's claim; the narrowest safe choice is that `run.ended` and `run.cancelled` only make the tracker forget the run. A second deviation: the Details row says the observer is keyed by the event's key; it is keyed by the attempt id, which is stable across replays and is what the port takes (0093). A third: the tracker is in memory (at most 64 attempts a run, 256 runs), so after a **process restart** an attempt recorded before it is not stamped, where the journal would let a replay recover it; the cost is a missed observation, never a wrong one, and a durable tracker waits for the journal's observer cursor. **Replay and failure:** a replayed step delivers its events again with the same keys; the attempts were forgotten when stamped, and `SiMemory::observe` keeps the first observation, so a second delivery stamps nothing (`a_replay_stamps_once` counts one `observe` call for three deliveries). The write is a spawned task; an error of the memory is a `warn!` and dropped, no Tokio runtime is a `warn!`, the plugin always answers `Ok` (ADR 0050 decision 1: an observer never changes a run). Tests, all in `crates/adam-llm-agent`: `src/si_observer/tests.rs` (12 cases: a passing check stamps a success, a failing one a failure, a base failure stamps nothing and leaves the attempt waiting, a claim and the run's end stamp nothing, only a later check of the same run stamps, a replay stamps once, a failing memory and a missing runtime leave the observer answering `Ok`, an event with no verdict is no evidence, a secret in an event never reaches the observation, the tracker is bounded, the subscriptions) and `tests/si_outcomes.rs` (through the loop with a scripted model: `si_record` then a passing check is a success, then a failing one a failure, a claim with no check stamps nothing, a handle without `with_outcomes` stamps nothing and the check still runs), and `bin/adam-coder/tests/si_check.rs` (the real `run_checks` emits `si.check` with `passed` true for a passing command and false for a failing one, nothing for a refused call, and runs as before where the event is undeclared). Mutations seen red (*2026-11-29*): making a failed check stamp `Outcome::Success` fails `a_failing_check_stamps_a_failure` and `only_a_later_check_of_the_same_run_stamps`; not draining the armed attempts fails `a_replay_stamps_once` (three `observe` calls); arming at `si_record`'s record instead of its `tool.completed` fails `only_a_later_check_of_the_same_run_stamps`; stamping on `preexisting` fails `a_failure_that_is_the_bases_stamps_nothing`. M6 (the defaults and the chart) is not part of this slice and is not needed by it: the observer rides on the handle `with_si_memory` already builds, which only exists when the memory is on. The port gained no method, so no store breaks.

**Amended 2026-11-29, the coder is wired.** `adam-coder` is the first client of L1, as `adam-agent` was the first to carry it: config `bin/adam-coder/src/config.rs` (`WorkerConfig::si_memory`, `si_memory_dir`, `parse_si_memory`, the same messages as `bin/adam-agent/src/config.rs`; `SI_MEMORY_DIR` through `adam_service::parse_dir`), the wiring `bin/adam-coder/src/si_memory.rs` (`with_si_memory`: `FolderSiMemory::open` over a `Scrubber` of the coder's `Redactor`, `Scope::agent(AGENT_NAME, "-", AGENT_NAME)`, the caller from the conversation id's subject, `.with_l2` over `LessonMemory::memory()`, the one store `l2_memory` builds, so no second connection), called from `bin/adam-coder/src/serve.rs` `build_agent` before the MCP servers connect. A folder that cannot be opened is a `warn!`; no folder is an `info!` once; an unknown `SI_MEMORY` is exit 78. Tests: `bin/adam-coder/tests/si_memory.rs` (the loader line appears with a folder and `si_recall`/`si_record` wait for it; off, no folder and an unopenable folder leave the request's tools and prompt byte-identical; one run loads the group, records and recalls) and the config test in `config.rs`. `first_request.rs` and `tool-tokens.txt` do not move: the test coder is built with no handle. Chart: `deploy/coder` `config.siMemory`, `siMemoryDir`, `siMemoryClaim`, `memory.urlSecret` (empty renders nothing, the default render is byte-identical; `tests/render-check.sh` section "The coder's memory"). Because `deploy/coder` is read by another-agentic-platform's parity goldens, say so in the pull request.

**Amended 2026-11-28, the seam.** [0093's page](0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md)
holds the evidence for the seam between the tiers. It changes the signatures recorded here: both ports are async, and
`SiMemory::observe` takes `(scope, &AttemptId, Observation)` with no `root_cause`. The "Details" rows for the promotion
rule and the reviewer are the functions and the port of its decisions 4 and 5. Nothing above is edited.

The tiers follow the owner's second answer of 2026-11-27 (quoted on the page for people): L1 is every memory local to
the agent (SIMemory and a code index), L2 every remote one, and L2's scope is its adapter's configuration.

**Amended 2026-11-28 (ANR-1292), the PostgreSQL adapter.** `PgMemory` (`crates/adam-store-postgres/src/memory.rs`,
feature `memory`): `connect`, `from_pool`, `with_table_prefix`, `pool`, `scope`, `migrate`, and the port's `record`,
`recall` and `retire` with the in-process reference's semantics (`crates/adam-memory/src/lesson_memory.rs`). The
adapter uses the port's own write path, exported for it: `prepare`, `MemoryError::backend`,
`MemoryScope::validate`, `Audience::validate` (`crates/adam-memory/src/lesson.rs`, `error.rs`). The table
`<prefix>memory_lesson` and its recall index are in `Sql::migrate` **unconditionally** — schema version 10 added them
(`memory_lesson_ddl`, `crates/adam-store-postgres/src/lib.rs`), and the current fixture, `tests/fixtures/schema-v11.sql`
(version 11), carries them — so a binary built
without the feature cannot leave one with it on a schema with no table. `record` is one transaction:
`pg_advisory_xact_lock(hashtextextended(scope || chr(31) || audience, 0))` (64-bit keys), the served count
and the key's state, the bound refused
as `AudienceFull`, an upsert keeping `created`. The synchronous port over the async pool is bridged by an owned
multi-thread runtime (`PgMemory::block_on`: `block_in_place` in a multi-thread caller, a scoped thread in a
current-thread one). The suite is `crates/adam-store-postgres/tests/memory.rs`
(`memory_conformance!(crate::make)`, a per-process table prefix and scope suffix; `ADAM_TEST_REQUIRE_DB=1` turns a
missing URL into a failure) plus one explicit two-scope test on one pool. Broken on purpose (*verified 2026-11-28*):
a constant scope in the adapter's SQL makes `memory_conformance::two_scopes_never_see_each_other` fail on "the second
scope saw the first scope's lesson" (and the explicit test with it); restored, the suite is 140/140 green. The MongoDB adapter
(ANR-1293) and Redis (ANR-1294) adapters are built too, recorded in the M2b row.

## The paper

*Self-Improvement Memory*, arXiv:2611.18856v1, 13 November 2026 (*verified 2026-11-27* by reading it).

* A **harness optimizer** proposes and selects edits to another agent's harness while the task model is frozen. SIM
  groups the selected edits by a **root-cause hypothesis**; each attempt keeps the edit and rationale, the tasks it was
  **predicted** to fix (written before evaluation), what was **observed**, and provenance (domain, benchmark, model,
  round) (§3.2, App. D.3).
* The whole record is read in the optimizer's prompt every round, with no retrieval (§3.2). Only the selected edit is
  written, failures included. The optimizer decides which entry a diagnosis matches (App. D.1).
* Carried across a benchmark or model change it beat carrying the harness alone in all ten settings, 2.36 points on
  average in a paired coding study of ten runs (p = 0.003) (§4.2 to §4.4).
* Its limits: one run per condition outside coding, compatible interfaces only, the procedure evaluated as a whole, an
  LLM judge in one domain (Limitations, Ethics). It is memory for the optimizer, not the task-solving agent (App. A.3).
  So task-time lessons (M1 to M10) are an adaptation, unmeasured until M10; M11 is the paper's own setting.

## adam-rs facts the decision stands on

| Fact | Where |
|---|---|
| No agent memory exists; `memory:` in an agent file is an ignored key (Claude Code's) | `crates/adam-agent-fs/src/load/agent.rs:34` |
| `Plugin` is built: deciding points, `events`, `observe`; no actions and no `tool_source` yet; no binary registers a plugin | `crates/adam-plugin/src/lib.rs:226` |
| `plugins:` in a folder names a registered plugin, inherited by subagents | `crates/adam-agent-fs/src/schema/agent.rs:550`, `crates/adam-assembly/src/def.rs:557` |
| A journaled step returns its record on replay | `crates/adam-runtime/src/ctx.rs:297` |
| Tools come through `ToolSource`, in groups loaded on demand | `crates/adam-llm-agent/src/source.rs:318`; ADR 0066 |
| The coder appends a slot's `AGENTS.md` inside `prepare_workspace`'s step | `bin/adam-coder/src/tools/project.rs:4` |
| The coder's checks are machine-observed outcomes | `bin/adam-coder/src/tools/notes.rs:149`, `bin/adam-coder/src/tools/checks.rs:578` |
| One marker for every redactor; the assembly's scrubber | `crates/adam-llm-agent/src/redact.rs:11`, `crates/adam-assembly/src/scrub.rs:14` |
| A caller is a bearer index, not a person; a person's identity is proposed, not built | `crates/adam-a2a/src/backend.rs:41`; ADR 0072 |
| adam-rs has no notion of a chat agent: a chat is a folder served by `adam-agent` | `docs/architecture.md:1639` |

The orchestration layer's person memory is its ADR 0091 (accepted 2026-11-24, *verified 2026-11-27*): tools only, the
person's own notes, off until turned on per agent. Its decision 8 leaves an adam agent's own memory to adam.

## Details the decision leaves to the slices

These are the draft's values; each is a deployment setting or a slice's to confirm, not decided beyond the owner's
answers recorded on the page for people.

| Item | Value |
|---|---|
| Ports and crates | `SiMemory` (L1), `Memory` (L2); `adam-memory`, `adam-memory-testkit` with `si_memory_conformance!`, `memory_conformance!`, `promotion_conformance!`; in-process references `InProcessSiMemory`, `InProcessMemory`; adapters as features of their own crates |
| Adapters by tier (decision 2) | L1: the in-folder store only, in a directory the deployment gives (a volume, or the container's own disk); no L1 adapter opens a network connection. L2: PostgreSQL, MongoDB, Redis, each on `MEMORY_URL` or, where the run store is the same database, its pool and a table prefix of its own |
| Bounds (decision 5) | per L1 scope 64 problems, 16 attempts each, 1 KiB a field, a root cause at most 200 characters; per L2 audience 128 lessons; attempts older than 90 days go unless they evidence an active lesson |
| L1 keys | deployment, caller, agent, kind `agent` or `repository:<host>/<owner>/<name>`; the key does not name a worker, so two workers' folders with one key are one scope when their evidence meets in L2 |
| L2 keys (decision 4) | the adapter's configured scope (draft `MEMORY_SCOPE`, by default the release's name: one per adam-coder; the same value in several deployments shares one store), then audience (agent names or `*`); every key and query of an L2 adapter carries the scope |
| Tools | `si_recall` is paged and notes to weigh an entry less when its model differs; a write is keyed `<run>/tool:<call id>`; the coder appends a slot's repository-scoped problems (at most 2 KiB) after its `AGENTS.md` inside `prepare_workspace`'s step |
| Observer | built (M5, see the amendment at the top): stamps from a check tool's `si.check` event after the `tool.completed` of the attempt's `si_record`, keyed by the attempt id; `run.ended` only makes it forget; outside the journal (ADR 0050 decision 1) |
| Preload | `recall: preload` reads in a step `si:load` every run of an agent built with the crate takes, so configuration never moves a seq (ADR 0050 decision 3); waits for a journal epoch (ADR 0076) |
| Promotion rule | within 30 days: 5 attempts observed as successes, from 5 runs and 3 conversations, in 2 L1 scopes, a Wilson lower bound of 0.6, none of the last 3 attempts failed |
| Promotion pass | `adam.memory-promote` on a schedule (ADR 0060, daily) in a process that holds the L1 folder; `evidence(l1, window)` is pure and the pass sends each problem's counts and scrubbed remedy to L2, upserted by (`promotion_id`, L1 scope key), `promotion_id` a hash of the normalised root cause and the audience; the watermark moves after the upsert. A parked schedule is claimed by any worker of the agent (ADR 0060), so it fits only when every worker mounts the same folder; otherwise each process runs the pass on a local timer (open question 6; M7 decides) |
| Promotion rule | `candidates(evidence, lessons, policy)` is pure, run by the review pass over the evidence in L2 of every L1 scope; nothing in L2 is served before the reviewer approves it |
| Reviewer | `adam.memory-review`: a folder, a model alias and limits from the deployment's settings; it gets a candidate and its evidence and returns a verdict and a reason, journaled; `MEMORY_PROMOTION=off` stops the pass |
| Settings | `SI_MEMORY` (`on` for `adam-coder` and `adam-agent`, `off` for `adam-engine`) is the ceiling; a folder's `si_memory:` may name `recall`, `preload_kib`, `record`, `scopes`; `MEMORY_URL` from a Secret enables L2; chart values `config.siMemory` and `config.memory` empty by default, rendering nothing |
| Exit 78 at startup | an unknown `si_memory` option, `on` over a store with no adapter, promotion with no L2 store, a secret-looking option |

## Slices: the proof of each

| Slice | Proof, seen failing first | Depends on |
|---|---|---|
| M1 | the L1 port and the in-folder adapter, L1's only one: a double that answers another scope or writes twice for one key fails `si_memory_conformance!`; 16 concurrent writers on one folder; a restart on the same folder reads what was written, on a fresh folder reads nothing | M0 |
| M2a | the L2 port, its testkit and the in-process reference: `memory_conformance!`; two configured scopes on one store never read each other's lessons; built | M1 |
| M2b | the PostgreSQL adapter (ANR-1292, built — the amending note above records its evidence); the MongoDB adapter is built (ANR-1293): `crates/adam-store-mongodb/src/memory.rs` (`MongoMemory`) behind the crate's `memory` feature, its cases written out by hand in `crates/adam-store-mongodb/tests/memory.rs` because a `#[test]` cannot skip (the `memory_conformance!` suite is the same 16 cases); `memory_conformance!` on each; two configured scopes on one database never read each other's lessons; it fails under `ADAM_TEST_REQUIRE_DB=1` with a URL unset (Rule 7). The Redis adapter is built (ANR-1294, *2026-11-28*): `crates/adam-memory-redis/src/lib.rs` (`RedisMemory`: one hash per `(scope, audience)`, key `<prefix>:<scope_len>:<scope>:<audience>`, WATCH/MULTI/EXEC through `redis::transaction`, one connection per call), `crates/adam-memory-redis/tests/conformance.rs` (`memory_conformance!(crate::make, crate::available)` — all sixteen `lesson_cases`, the two-scope case on one server — behind a per-process key prefix), `crates/adam-memory-redis/tests/redis.rs` (`a_value_that_is_not_a_lesson_is_corrupt`, `a_dead_port_is_a_transient_backend_failure`, `an_empty_scope_is_refused_before_any_connection`), gated on `ADAM_TEST_REDIS_URL` through `adam_core::testing::test_env` (fails under `ADAM_TEST_REQUIRE_DB=1`); the compose service `redis` (`compose.yaml`) runs `appendonly yes` and `maxmemory-policy noeviction`, the durability the ADR's amendment names; CI's `conformance` and `coverage` jobs provide the server | M2a |
| M3 + M4 | a folder `off` is off; `SI_MEMORY=off` beats a folder `on`; an unknown option exits 78; `memory:` stays ignored; a replay past `journal_put` asks the store nothing; a secret in a field is refused; a repository entry is not served without its slot | M1 |
| M2c | `adam-store-mongodb`'s `memory` feature: `MongoMemory`, one document per lesson keyed by scope, audience and root cause; the rules are `adam_memory::prepare`'s; the L2 conformance suite's fifteen cases pass against a real MongoDB, including two scopes never seeing each other. The audience limit is a read-then-write check, not an index | M2a |
| M4 tools (part) | `crates/adam-llm-agent/src/si_memory.rs`: `SiMemoryHandle` + `SiRecall`/`SiRecord` as ordinary `Tool`s, the attempt id being the call's (a retry writes one attempt) and a secret refused with a permanent error; unit tests over `InProcessSiMemory`. **Not wired**: nothing registers the pair or declares the `memory` group until the L1 directory is decided (ANR-Q150) | M1, M3 |
| M5 + M6 | **M5 built (2026-11-29)**: a passing check stamps a success, a failing one a failure; a panicking observer leaves the run unchanged; the coder's first request is byte-identical but for one loader line; `deploy/coder` renders unchanged by default (the chart is read by another repository: say so in the pull request) | M4 |
| M7 + M8 | `promotion_conformance!`: the same evidence twice is one lesson; evidence from one L1 scope alone is never a candidate; an active lesson is not served outside its audience; a candidate no one approved is served to nobody; a text naming a repository is never sent to L2 | M2a, M5 |
| M9 + M10 | a lesson whose evidence turns is retired and no longer served; the study runs with and without memory from one build | M8 |
| M11 | its own ADR before code | M10 |

New adapters follow `adam-store-adapter`. A new required trait method on `SiMemory` or `Memory` breaks implementers:
say so in the pull request and the crate README (Rule 2).

## The code index, an L1 memory beside SIMemory

The draft compared SIMemory with a code index and rejected the index as SIMemory's store; the owner's second answer
counts it as an L1 memory of its own (decision 1). `lci-mcp`, from `adorsys-gis/lightbridge-code-intelligence` (a
tree-sitter graph and embeddings in SQLite, MCP over stdio; seven tools, shallow clone at `beff555`, *verified
2026-11-27*), answers "where is this code and who calls it", rebuilt per revision into a new generation swapped in
atomically. It is local (a file next to the agent), so it is L1. SIMemory answers "what did we try for this problem and
did it work": outcomes of runs, not derivable from the code, so the index cannot hold them. The two stay separate: the
agent reaches the index through its own MCP tools, `si_recall` never reads it, an attempt's code anchors are text, and
memory never calls the index. Its generation swap is a good precedent for a retention sweep that never serves a
half-written state.

## Is there a protocol for memory between agents (Context)

Searched 2026-11-27 (web search; *verified* that these documents exist on that date, their adoption *unverified*):

* MCP standardises an agent's access to tools and A2A the messages between agents; neither specifies memory.
* *Mesh Memory Protocol: Semantic Infrastructure for Multi-Agent LLM Systems*, arXiv:2604.19540, submitted 21 April 2026,
  a single-author preprint (spec v0.2.3, one SDK by its author): https://arxiv.org/abs/2604.19540
* The Akashik Protocol, announced as an open specification for shared memory between agents, storage left to the
  implementer: https://dev.to/sahildavid/the-missing-layer-in-the-agent-stack-why-i-wrote-a-shared-memory-protocol-for-ai-agents-4eoi
* Also found, as early: an individual IETF Internet-Draft, `draft-infantado-agent-memory-architecture-00`
  (https://datatracker.ietf.org/doc/html/draft-infantado-agent-memory-architecture-00), and a W3C community group,
  *AI Agent Memory Interop* (https://www.w3.org/community/ai-agent-memory-interop).

None is a standard. If one matures, it is an L2 adapter behind `Memory`, passing `memory_conformance!` like the others;
no slice waits on it.

## Checks for this page

```sh
npm --prefix tools/docs-check ci
node tools/docs-check/check-docs.mjs
git ls-tree --name-only origin/main docs/decisions/ | tail -3   # the number is free
```
