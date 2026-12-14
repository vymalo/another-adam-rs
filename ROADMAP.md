# Roadmap

For agents: [the evidence and how to re-check it](.agents/docs/reference/roadmap.md)

This is the library's own roadmap: what is built, what is missing, what is half done and what is big. The other
repositories of the family keep their own:
[another-agentic-system](https://github.com/vymalo/another-agentic-system/blob/main/ROADMAP.md) (with the milestones),
[another-agentic-platform](https://github.com/vymalo/another-agentic-platform/blob/main/ROADMAP.md) and
[another-agentic-images](https://github.com/vymalo/another-agentic-images/blob/main/ROADMAP.md).
The feature table by area is in the [README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/README.md#features); every setting by surface is in
[Parity](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/parity.md).

Each row names a card (`ANR-NNN`), a GitHub issue, or says "no card yet". Where a row says *proven*, it says what
proves it. Everything else is built and not yet proven.

## Where it stands (2026-12-13)

* The library is wide and green on mocks: the durable loop, three stores, A2A 1.0, the coder and the folder agent.
* Almost nothing here has run against a real model, GitHub or cluster.
* Releases are published: `v0.7.0` (2026-11-28) was the first to pass its release run, and `v0.32.0` to `v0.34.0` passed
  theirs. `v0.35.0` (2026-12-13) was still running when checked. `v0.26.0` and `v0.27.0` failed (release gate row).

## Built and proven

Proven means CI runs it. The list of features is in the [README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/README.md#features); these are the parts the rest
stands on.

| What | Proof |
|---|---|
| The durable loop: journaled steps, leases, a run resumed by any worker, state as a head and an append-only transcript ([ADR 0055](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0055-a-runs-state-is-a-head-and-an-append-only-transcript.md)) | the store conformance suite on PostgreSQL 18, MongoDB 5.0 and 8.0, and SQLite |
| The A2A 1.0 server and its extensions | the dev stack's end-to-end scripts, on a scripted model |
| Folder agents, `#[tool]`, subagents, MCP servers | CI, on mocks |
| The coder's tools: paged reads, plan, skills, commands that keep running, language servers ([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md)) | CI, on mocks |
| Run pods, the egress proxy and the git sandbox: the chart's objects on kind | the `run-pods` CI job on kind |
| Crates by concern; each block in [section 5](docs/architecture/05-building-block-view.md) | CI and the store suite |
| The release flow: a tag publishes an `X.Y.Z` coder image, an agent image, a chart and the `adam-agent` archives with `SHA256SUMS` | the `v0.25.0` release run (every job passed); anonymous manifest requests for the three packages answered `200` (2026-12-08). Signatures not verified |

## Missing: not started

| What | Why it matters | Card |
|---|---|---|
| The store service, so an agent's pod holds no database credential ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md), slices 4 to 7) | no credential in an agent's pod | no card yet |
| Replicated SQLite and a run resumed on a new machine ([ADR 0078](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0078-a-sqlite-store-is-replicated-per-commit-and-a-new-machine-resumes-from-the-copies.md), proposed) | a device that is lost keeps its runs | no card yet |
| A folder agent that sleeps and waits on a named queue ([ADR 0074](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0074-a-folder-agent-can-sleep-and-wait-on-a-named-queue.md), proposed) | long waits without a held run | no card yet |
| Metrics and traces for the whole runtime ([ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md), proposed; the OTLP layer is composed by the four binaries and two span kinds are built, no metrics listener yet) | an operator sees what the runtime does | ANR-268 |
| Which L1 problems the promotion pass reads: every caller's, not only the agent's own (options in the pull request that added this row; no port change decided) | a deployed pass finds a candidate | no card yet |
| A coder's snapshot plugin ([ADR 0050](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0050-hooks-around-the-agent-loop-compiled-first-and-programs-second.md), H11; `ExecHook` (H10) and the chart's volume for hook programs (P3, 2026-12-10) are built) | a run that can be reverted | no card yet |
| The dev TUI, host adapters (axum/tower), sandboxes as adapters | not planned | no card yet |
| A folder's own `compaction` subagent ([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md), slice 9) | compaction is a single summary today | no card yet |
| Images out, made by the model | deferred by the owner until a provider is named | no card yet |
| Editing workers and sub-agent worktrees | on hold | no card yet |
| Encrypted webhook credentials and an extended card per caller | A2A push notifications ([ADR 0030](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0030-a2a-push-notifications-list-tasks-extended-card-signatures.md)) | no card yet |

## Incomplete: started but not done, or built but unproven

| What | State | What would prove it | Card |
|---|---|---|---|
| The Homebrew path for `adam-agent` (#495) | the `v0.25.0` run passed the four builds, the four Homebrew install jobs and the tap proposal. Not checked: the tap pull request. #495 and #530 were merged without CI (the owner, 2026-11-28) | a `brew install` from the tap on a clean machine | ANR-1203 |
| The release gate on the newest tags | `v0.26.0`: Trivy found HIGH tar CVEs in the base image (#876 moved the pin). `v0.27.0`: a runner was lost, so no archives were published (#887); its images and chart answer `200` with signature tags (2026-12-10). `v0.32.0` to `v0.34.0` passed | a passing run on the next tag | no card yet |
| The coder, chat to pull request | proven on a scripted model, a mock GitHub and a local git server; never on GitHub.com, never on a real model | a live run to a real pull request, and the bench on a real model ([bench](bench/README.md)) | [#102](https://github.com/vymalo/another-adam-rs/issues/102) |
| Model client and credentials | proven on mocks; the nightly live test skips without its secrets; the device sign-in and the injector have never met a real provider | the nightly job with secrets, and the human test of usage and reasoning against a real gateway | [#102](https://github.com/vymalo/another-adam-rs/issues/102) |
| Run pods | the chart's objects run on kind; a run on a real model through a run pod is not proven | the same run on a real cluster | no card yet |
| A run pod holds no model key ([ADR 0038](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0038-the-coder-drops-opencode-and-adam-acp-stays-a-library.md)) | built: a run pod holds no Secret, and the policy refuses any (#401) | done: shown by the render check and kind | [#119](https://github.com/vymalo/another-adam-rs/issues/119) |
| The coder checks who the person is and their access ([ADR 0072](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0072-the-coder-verifies-who-the-person-is-and-asks-github-before-it-touches-a-repository.md), accepted 2026-12-12) | slice 1 built: the person's assertion is verified (`PERSON_*`, off by default). The GitHub check is not built | a person is refused a repository they cannot reach | [#121](https://github.com/vymalo/another-adam-rs/issues/121) |
| A git mirror per person | built (#960; slice 2 in #961); the sweep of idle and old shared mirrors is built, off by default (`MIRROR_IDLE_TTL`) | a run pod cannot read another person's refs ([`kind-person-mirrors.sh`](deploy/coder/tests/kind-person-mirrors.sh)) | [#122](https://github.com/vymalo/another-adam-rs/issues/122) |
| The package cache | settled: no shared writable cache; the chart mounts none, and only a named claim is admitted (ADR 0040, amended 2026-11-26) | a run cannot read what another's build wrote ([`kind-cache-isolation.sh`](deploy/coder/tests/kind-cache-isolation.sh)) | [#123](https://github.com/vymalo/another-adam-rs/issues/123) |
| The Helm chart | renders and goldens only; never applied with more than one worker; no database backups; `flock` on network volumes unverified | a rollout of several workers on a real cluster | [#127](https://github.com/vymalo/another-adam-rs/issues/127) |
| The coder's database for scale | pruning is built (`RUN_RETENTION_DAYS`, default 90). Pooler CI passes. Not built: backups | backups, cluster pooler check, chart values for several instances | [#127](https://github.com/vymalo/another-adam-rs/issues/127) |
| The SQL adapters keep their rules in the database ([ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md)) | every slice is built (PostgreSQL schema version 14, SQLite 4; checked in the code 2026-12-10) | the store suite after each slice | ANR-1148 |
| The activity route for scaling ([ADR 0083](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0083-the-activity-route-has-a-listener-and-tokens-of-its-own.md)) | the listener, its tokens and the revision route (#962) are built and every store answers `openRuns` (ANR-1575); no scaler has used them on a cluster | the platform's operator reads it on a cluster | no card yet |
| A run's signed requests ([ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md), [0086](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0086-a-run-signs-its-model-requests-with-a-certificate.md)) | turns and heads are signed. adam signs no model request (ADR 0104, 2026-12-03): the run certificate and its ports are gone, and the person's COSE envelope and its binding go with each call; [#445](https://github.com/vymalo/another-adam-rs/issues/445) closed 2026-12-01 | a real gateway checks the pair | [#102](https://github.com/vymalo/another-adam-rs/issues/102) |
| A subagent in the background, as a session ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md)) | 7 of 8; the coder's kept-open helpers are built in part | the coder keeps a helper open across rounds | no card yet |
| Hooks ([ADR 0050](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0050-hooks-around-the-agent-loop-compiled-first-and-programs-second.md)) | the library's hooks, `plugins:`, the `audit` plugin and the program adapter are built, and so are the deployment's hooks file and switch and the chart's `config.hooks.*` values. The coder registers `audit`, and the dev program vetoes every push (2026-12-13) | `dev/hooks-e2e.sh` green on main | no card yet |
| A repository's own environment ([ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md)) | the image, the pulled digest, the lifecycle commands (`onCreateCommand`, `postCreateCommand`, `postStartCommand`: once per pod, 10 minutes, a failure refuses), `containerEnv`, `remoteEnv` (never replacing a name the deployment sets) and the reset at the next tool call when `devcontainer.json` changes are built. A restart redoes or resumes the setup from the notes | its acceptance | no card yet |
| Images in | built, off by default; the provider's wire shape is unverified | a real provider's answer | no card yet |
| The memory ([ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)) | the ports, the in-folder adapter, the in-process adapter, the PostgreSQL, MongoDB and Redis adapters and the two tools are built, and the coder serves a prepared repository's approved lessons after its `AGENTS.md` ([Project instructions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#project-instructions), ANR-1461); the promotion pass (ADR 0096) is built, off by default, and L1 is on by default in `adam-agent` and `adam-coder` | the paired study in the bench | ANR-1461; the rest: no card yet |
| The engine (`adam-engine`) | a chat agent on SQLite; phones are type-checked only; MCP servers, remote subagents and an access tier are built behind features. Not on Windows yet: `adam-git-sandbox` and `adam-workspace` are ported (#950 to #952); `adam-engine` is not. ADR 0114 (proposed) designs the backend | an application on a phone; `adam-engine` in the Windows check | [#783](https://github.com/vymalo/another-adam-rs/issues/783) |
| Parity gaps between surfaces | #274, #282 and #284 are closed and built; the table itself was not re-read | the [parity table](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/parity.md) with no gap | no card yet |
| Known gaps in the docs | written in [Child runs](docs/reference/child-runs.md#known-gaps) (2026-12-11), none fixed: a stranded pinned run, session calls that run in turn, a cancel that misses a remote task of a tool's own | a fix for each, or an owner decision | no card yet |

## Needs more time

| What | Why it is big |
|---|---|
| The first live run of the coder | It needs a real model, a real GitHub and a real cluster at once. Each has its own unknowns: the provider's wire shapes, a GitHub App on every account, the CNI that enforces the network policy. It also waits on the platform's operator and the orchestrator, which are other repositories. |
| A coder safe for many people (#119, #121, #122, #123) | Four linked pieces: no key in a run pod, the person's identity, a mirror per person and a cache that a run cannot poison. The identity piece depends on the orchestrator ([ADR 0072](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0072-the-coder-verifies-who-the-person-is-and-asks-github-before-it-touches-a-repository.md), accepted 2026-12-12). |
| Running the coder at scale (#127, the store service, replication) | It needs a database that is sized, backed up and pruned, and a load test that names the real limit before the store service is worth building. |
| The memory (ADR 0081) | What is left is the paired study, which needs a real model to say anything, and the open question above. |
| The run's observability (ADR 0075) | A new pipeline that must say nothing about a person; the redaction rules are the work. |

## From the family's roadmap

The family's roadmap, read on 2026-11-28, named these items of this repository that the tables above do not. Each row
keeps the state and the date it had there; none was checked again.

| What | State then | Card |
|---|---|---|
| Versions, so code can change while runs are in flight | Missing (2026-11-20). A deploy that changes which steps run fails those runs with `NonDeterminism` (ADR 0004, decision 4). The state envelope is versioned for a mixed fleet; the steps are not | tracked by [sys#402](https://github.com/vymalo/another-agentic-system/issues/402) |
| A conversation keeps its repository checkouts between jobs | A must of R3, the cloud release (2026-11-19). Done when a second job continues a dirty tree and says so | [sys#341](https://github.com/vymalo/another-agentic-system/issues/341) slices 1 to 4 |
| A run pod's size class in `usage/v1` | A must of R3 (2026-11-19): `usage/v1` reports a run pod's size class with its seconds, so a run at its limit is refused before dispatch | new ticket; [sys#282](https://github.com/vymalo/another-agentic-system/issues/282) |
| The embedded slices left ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)) | Musts of R2, the desktop release (2026-11-19): the person's directory and a local agent (slice 7), macOS on a self-hosted Mac runner (slice 8), the local sandbox (slice 9) | [sys#387](https://github.com/vymalo/another-agentic-system/issues/387) |
| The bench against OpenCode, with intervals | R2's first exit criterion: a baseline, not a gate. A pilot of 5 tasks, 40 runs and one model put adam's quality ahead; its cost per run was about 4× OpenCode's (2026-11-21) | [sys#345](https://github.com/vymalo/another-agentic-system/issues/345) slice 8 |
| `workspace` as the default dev container for a repository without a `devcontainer.json` | Slice 7b of ADR 0052, decided 2026-12-12 (by digest, opt-in per repository). Built, chart too (7c, #955); names (`RUN_POD_WORKSPACE_IMAGE`, `.adam/environment.json`) are a draft | no card yet |

## Next

1. Check the `v0.35.0` release run. The owner decides on re-publishing `v0.26.0` and `v0.27.0`. Then run `cosign verify` on a release.
2. Run the Homebrew path once for real: merge the tap pull request, and `brew install vymalo/tap/adam-agent` on a clean machine.
3. Run the person's envelope and its binding through a real gateway ([#102](https://github.com/vymalo/another-adam-rs/issues/102)). A device's COSE envelope is accepted today; a compact JWS is refused.
4. Run the coder once against a real model and a real GitHub ([#102](https://github.com/vymalo/another-adam-rs/issues/102)), and the bench with it.
5. Finish [#121](https://github.com/vymalo/another-adam-rs/issues/121) (the access check waits on the orchestrator's lease), then build [#122](https://github.com/vymalo/another-adam-rs/issues/122).

## How this page is kept

It is updated in the same pull request as any change that moves a row: a slice built, a proof run, a gap found.
A row moves down only with its proof named. The README's feature table and this page must agree; when they do not,
this page is the one to fix first.
