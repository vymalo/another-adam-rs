# 0048. A benchmark harness for adam-coder and OpenCode

Status: **Accepted** (2026-11-17), an owner decision: the harness, the task mix, one model in two arms, the cap, the
pilot, resume, and that the owner runs it. Slice 1 (the meter, cost and cap, the ledger, the configuration, the
statistics and the report), slice 2 (task sources, selection, the environment check, grading), slice 3 (the agent drivers,
the stack, the dry run) and slice 4 (the pilot and the run) are built. The five defaults at
the end are the owner's to confirm.

## Context

The owner wants to know how `adam-coder` compares with OpenCode on real coding tasks, on one model, with one
reasoning setting on and one off, and what each costs. No harness exists here, and a comparison is only worth
reading if the two agents get the same tasks, the same environment and the same meter, and if the money spent has a
hard ceiling. The owner's endpoint, model, prices and key are private and must never enter the repository.

## Decision

1. **A harness in `bench/`**, Node ESM with no dependencies, outside the Rust workspace (not under `crates/` or
   `bin/`), changing no Rust code and nothing under `dev/`. It reuses what `dev/` already has (the git server, the
   Podman service, the GitHub mock) in later slices. Its CI is `.github/workflows/bench.yml`, on changes under
   `bench/`. How it works: [`bench/README.md`](../../bench/README.md).
2. **Tasks.** SWE-bench Pro V2, 80 tasks, seeded and stratified by repository, pinned by upstream commit and
   checksum; at most six of our own, mined from the public repositories and written up by the owner, reported apart.
   No task content is copied into this repository: the lock file holds ids, checksums and image digests only.
3. **One model, two arms.** An arm is a JSON fragment the owner writes in the local configuration and the meter
   merges into every request. No paid probe: the pilot shows whether the "off" arm cuts reasoning tokens.
4. **One meter.** Every model call of both agents goes through one proxy that injects the key, rewrites the model,
   merges the arm, clamps the output limit and counts tokens and cost. It is the truth for the cost and the cap. The
   agents' own counts are shown beside it and never used for the cap.
5. **A hard cap, as reservations.** A run reserves its budget before it starts and is never started if the
   reservation would cross the cap; a call whose worst case would cross its run's reservation is refused with 429.
   Money is integer micro-dollars. A call with no usable `usage` is charged its worst case and flagged. The cap is
   soft by one call per running slot: a call that reports more usage than its worst case takes its run, and the
   total, past the reservation by that call's excess, and the next call is refused. Every call also has a size and
   a time limit, one completion (`n` = 1), and the agent never sees an upstream error body; the numbers are in
   [`bench/README.md`](../../bench/README.md).
6. **A ledger and resume.** An append-only record of every state change of every run and every call. A finished run
   is never repeated; an interrupted one starts again and its spend stays as waste, but at most twice: the third
   interruption ends the run `Failed_infra` for good; a run being graded is graded again and never run again. The
   ledger has one writer, held by a lock file that is linked into place so it never exists without its pid.
7. **Grading** is by patch replay in a pristine image, three times, two of three to pass (slice 2).
8. **A pilot first** (slice 4): 20 runs set the per-run budget; the full run starts only after the owner confirms the
   projection.
9. **The owner runs it**, on the owner's machine and endpoint. Private values are in a file outside the repository,
   which the harness refuses to read from inside any work tree, and a key is only ever read from the environment.
   The report shows the model's label, never its id.

The report says what it does not claim: no general ranking, no comparison with public leaderboards, no significance
where the intervals overlap, no real billing, no per-language conclusion below 15 tasks.

| Slice | What | State |
|---|---|---|
| 1 | meter, cost and cap, ledger, configuration, statistics, report, this ADR, CI | built |
| 2 | task sources, selection, the environment check, grading | built (2026-11-17) |
| 3 | agent drivers, the compose stack, the dry run, `doctor` | built (2026-11-17) |
| 4 | `pilot`, `run`, blocks and slots, the projection | built (2026-11-17) |

## For the owner to confirm

Defaults, each changeable in the local configuration:

1. Two slots (two Podman services of 4 CPU and 12 GB each).
2. 3 USD per run before the pilot; after it, the pilot's 95th percentile times 1.5 for each arm, printed as a
   projection that the owner confirms before the full run.
3. The two arms are JSON fragments the owner writes; there is no paid probe.
4. At most six own tasks from adam-rs, reported apart from the rest.
5. If nested Podman fails under rootless Docker: host rootless Podman first, k3d run pods second; `doctor` says
   which.

## Consequences

* A comparison that holds the environment, the model and the money fixed, and says plainly what it cannot show.
* A harness that costs nothing to test: the tests use a scripted OpenAI-compatible server and spend no tokens.
* The meter's worst case is an estimate (one token per three bytes of input, the clamped output); an endpoint that
  reports more than it makes the global stop, not the reservation, hold the cap, so the cap is soft by that one
  call's excess per running slot.

## Verified and unverified

* *Verified 2026-11-17* (`scaleapi/SWE-bench_Pro-os`, `README.md` and `v2/README.md` on `main`): V2 is 642 validated
  tasks in 11 repositories as Harbor task directories, with public images
  `ghcr.io/scaleapi/swe-bench_pro-v2:<instance_id>` (linux/amd64, anonymous pull) and a locked protocol: no network
  for the agent, grading by patch replay in a pristine image. The harness is MIT; the task content is under each
  upstream repository's licence.
* *Verified 2026-11-17* (OpenCode `packages/opencode/src/cli/cmd/run.ts` at v1.19.6): `opencode run` has
  `--format json`, `--model`, `--auto`, `--variant`, `--dir` and `--title`; `--auto` and `--variant` also exist in
  v1.18.33.
* *Unverified*: the size of the task images; whether `--title` stops OpenCode's extra title call; whether an endpoint
  honours `stream_options.include_usage` and reports cached and reasoning tokens as
  [ADR 0032](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0032-usage-per-model-call.md) assumes; whether nested Podman works under rootless Docker.

## Amended 2026-11-17: slice 2 is built

The task sources, the statement lint, selection, the environment check and grading by patch replay are in
`bench/lib/*.mjs` (`bench/README.md`, "Tasks" and "Grading"). Decisions the slice took, none changing the above:

* One task format for both sources, the Harbor layout; the validator refuses a task with a part missing, an unreadable
  `task.toml`, an image not pinned by digest and an agent network other than none. Upstream names images by tag, so a
  digest is resolved by `bench tasks check` and kept in `$BENCH_HOME`, never in the repository.
* The upstream commit is the owner's, in the local configuration (`tasks.upstreamCommit`); there is no default.
* An own task is two files in the repository (the statement and `own.json`: commit ids, test command, toolchain pins).
  Its task directory, its hidden tests (read from the owner's clone) and its image are built under `$BENCH_HOME`.
* The environment check runs from the clone path the agents will use, with the top-level ignored entries linked to
  `/app`'s and `/app` rewritten in `test.sh`; it also records a `.devcontainer` at the base, and selection drops those tasks.
* Grading runs through a `Containers` interface; `PodmanRemote` builds `podman --remote` arguments with a pure function.
  Mount sources are paths as the Podman service sees them, so the service must share the harness's work directory.

*Unverified*: everything that needs a container service (the `podman --remote` options of the version in use, bind
mounts of harness paths, digests of pulled and locally built images, running a locally built image by digest, the
clone-path check on real images), where `SHA256SUMS` and the task directories sit under `v2/`, the form of `solution/`
in upstream tasks, and the image sizes. The Docker-gated test (`bench/test/docker.test.mjs`) has not been run.

### Amended 2026-11-17: after a blind review of slice 2

Grading runs the agent's code, so no grader can be made tamper-proof against code that runs inside it. The harness
therefore makes tampering hard and visible, and says so in the report:

* **Nothing but files from the agent's tree.** The patch is made in a clone the harness owns; the agent's `.git`
  (configuration, filters, hooks, attributes) is never read. The base's `.gitignore` decides what is left out.
* **Stripping and the suspect list.** Changes to the tests and to the machinery that runs them are removed from the patch
  and recorded; changes that configure tests, a reward that came with a failed exit status, and a patch that mentions the
  grading's files are graded as they are and listed in the report as **suspect**, with the patch path, for a person to read.
* **Every signal must agree.** A pass is exit status 0, a reward of exactly `1` written during the attempt, in a
  directory of that attempt, and no error.
* **An invalid grade is not a fail.** An attempt with an infrastructure error is tried twice more; still one, the grade is
  `invalid`, left out of the rates and listed.
* **The verifier's network is an allow-list** (`none`, `default`, `public` or a name the owner lists; never `host`).
* The upstream tree is verified whole (every file listed, no symlink, normal paths), a check result is tied to the task's
  checksum and image digest, the environment check also runs the gold through the real `/app` path, and the miner reads
  `cfg` predicates, more test paths, exact lockfile names and binary source files.

*Unverified* (added): that the stripping list covers the test machinery of every language in the task set, and everything
the container service must still prove (see above).

## Amended 2026-11-17: the owner chose OpenCode V2 (`@opencode/cli`) for the benchmark

Amended 2026-11-17: the owner chose OpenCode V2 (`@opencode/cli`) for the benchmark.

The benchmark compares adam-coder with OpenCode V2 (`@opencode/cli`, 2.x), not the 1.19.x line above. The pin is the
platform package `@opencode/cli-linux-x64` 2.3.0 (published 2026-11-13), checked against its npm integrity before it is
mounted read-only. Every fact about OpenCode in "Verified and unverified" above was about 1.19.x and is superseded by the
table "OpenCode V2" in `bench/README.md`, which was checked against the 2.3.0 binary and source on 2026-11-17. Where 2.x
differs the harness follows 2.x: `run` has no `--dir` and takes `--standalone`, the export is `opencode session export`,
the tools are `shell`, `subagent` and `path`-taking `write`, and `question` is denied. V2 runs subagents in the background
and `run` waits for them; the harness leaves them on and bounds the run by its time limit.

## Amended 2026-11-17: slice 3 is built

The stack, the two agent drivers, the runner, `bench doctor` and the dry run are in `bench/` (`bench/README.md`: "The
stack", "The agents", "The runner", "`bench doctor`", "The dry run"). Decisions the slice took, none changing the above:

* **One pin file.** `bench/pins.json` holds the coder image (tag, digest, revision) and OpenCode (package, version,
  integrity); `bench/compose.yaml` names the same coder image and a test holds them equal.
* **adam runs on settings that exist** (`ALLOW_LOCAL_REPOS`, the devcontainer settings, a WireMock mock of GitHub) and on
  the agent folder of the image's revision **without `mcp.json`**. Polling `GetTask` decides; a first `input-required` gets one
  fixed reply; the second, the time limit and a meter refusal cancel the task.
* **Two internal networks for each slot, relays on the only network with the internet.** A Podman service is on a network whose
  only other member is its slot's meter relay, so a task's commands reach the meter and nothing else; a coder is on its slot's
  network and reaches neither a Podman service nor the other slot; only five relays, each forwarding to one fixed address, are on
  `egress`. The harness reaches each Podman client through `docker compose exec`: no socket is published. Grading runs on a
  `grader` service that no agent can reach. A test over the rendered compose file holds every member list.
* **The base of a task** is its repository plus one commit that links the ignored top-level entries to the image's;
  both agents clone it, and the links are left out of the patch.
* **Refusals end a run.** A call the meter refuses ends the run `budget_hit` (or `stopped_by_cap`); for OpenCode, which
  retries a refused call, the harness stops the container.
* **The runner is sequential with one slot.** Blocks, slots at once and the pilot are the next pull request's.
* **The dry run** drives both agents through three self-test tasks on a scripted model and asserts, from the ledger, the
  grades 1, 1, 0, the cost, a run over budget and a kill with a resume. It is started by hand (`workflow_dispatch`).

*Unverified*: everything that needs a container service, and none was available where the slice was written (the compose
stack, nested Podman under rootless Docker, `docker compose exec` as the Podman client, the relay through the host gateway,
the coder with no `mcp.json`, OpenCode V2 in a task image, the dry run itself). The list is in `bench/README.md`, "Unverified".

## Amended 2026-11-17: after a blind review of slice 3

The host trusts no place a container could write. The review found that host git ran in a base repository a container had
written (a planted `url.insteadOf` and `core.sshCommand` would have run on the host with the model's key in its environment), and
several places where the harness read or deleted files a container made. The decisions:

* **One principle:** the host never runs git in, reads a file from, or deletes a file in a place a container could write. What a
  container wrote comes out as a tar stream parsed with limits (regular files and directories, links only in a work tree and never
  followed, names refused when they leave the target, caps); what a container left is removed by a container and checked.
  Host git runs in an allow-listed environment (no key) and `ls-remote` runs in an empty directory that is not a repository.
* **adam's git runs in a git sandbox** (the same coder image), the coders are on no network with internet, and every run has a
  repository of its own on the git server, so no run sees another's branches. The base is pushed by a one-shot container.
* **Narrow mounts and a grader.** An agent's service mounts its slot's volume and one read-only directory, never `$BENCH_HOME`;
  grading and the environment check run on a separate `grader` service.
* **The run proves it used the task image** (a container of its digest ran, else `Failed_infra`), **the slot is reaped before and
  after** every run, **the agent is stopped and that is confirmed before its tree is read**, and **the meter's record tells the
  infrastructure from the agent** (`lib/classify.mjs`).
* **Fairness:** one step limit, one context window (required) and one cancel grace in the configuration (`limits`), used the same way: a polite stop, the grace, a forced stop, for both agents; OpenCode's exit
  is the container runtime's; one nudge ever; every request has a timeout; the meter binds to the loopback by default.

*Unverified*, as before: everything that needs a container service. `bench/README.md`, "Unverified", lists what each fix could not
prove here.

## Amended 2026-11-17: slice 4 is built

`bench pilot`, `confirm`, `run` and `regrade` are in `bench/` (`bench/README.md`, "Pilot and run"). Decisions the slice took, none
changing the above:

* **The pilot is a prefix of the plan.** The full order is seeded blocks (one task through the two agents and two arms); the cells of
  a block follow a cyclic Latin square, so each round of four blocks has every cell at every position. The pilot is the first five
  blocks, in the same ledger, so the full run does not repeat them and the cap counts their spend.
* **The budget is a file the owner confirms.** After the pilot, an arm's budget is the 95th percentile of its finished runs' cost
  (both agents together) times 1.5; the projection prints what the rest would reserve and, by the mean, spend. `bench run` refuses
  to start (before the stack is touched) without `bench confirm`, and the file is void when the model id, prices, arms, limits,
  context window, pins or the task locks change. A projection above the cap needs `--over-cap`, twice.
* **Two slots, one at a time to start.** Runs start in block order. A run whose reservation does not fit waits for another to end
  (a reservation is a ceiling, and what a run did not spend is free); one that does not fit with nothing to wait for is
  `NotStarted` and nothing after it starts, so a stop at the cap leaves whole blocks.
* **Regrade needs one new ledger transition**, `Done` to `Grading`, allowed only by `bench regrade` and only for a result that is
  `invalid`; a valid grade stays final.
* **The report gains** cost per run, the cache-hit rate (cached over input), a table of infrastructure failures and a cost row for
  each source; adam-rs's own tasks are the source `own-self`.

*Unverified*: `realHarness` and everything below it that needs a container service (two slots on a real Podman service, the pulls
of task images, the own-task images on a slot's service, a budget below one call's worst case). `bench/README.md`, "Unverified".

## Amended 2026-11-17: after a blind review of slice 4 and a smoke test on a real model

The review found one critical and seven major faults; the smoke test found six more. The decisions, each held by a test
(`bench/test/fix4.test.mjs` and the files it names in `bench/README.md`):

* **The ledger is bound to one configuration.** Every run carries a keyed fingerprint of the model id, prices, arms, limits, context
  window, pins, locks, seed and self repository. A command refuses a ledger of another one and says to use a new `BENCH_HOME`;
  nothing pools two. This supersedes the earlier statement that a pilot is "reused if the configuration digest is unchanged".
* **The pilot is not a result.** Its blocks run again in the full run under the confirmed budget; the pilot is reported apart and is in
  no rate. This amends the note of slice 4 that the pilot is a prefix whose runs the full run does not repeat.
* **The budget has a floor** (1.5 p95 plus the largest worst case of one call, and never under two worst cases), a censored pilot needs
  `--censored`, and the projection is checked against the live cap at every run.
* **Whole blocks.** A block is held whole before its first run starts; a block that does not fit is not planned. `NotStarted` is not
  final: a later start with room plans it again. This amends the slice 4 note that said "a stop at the cap leaves whole blocks"
  where runs were reserved one at a time.
* **Host git** of the upstream clone runs in the allow-listed environment. **The grader's network window is alone** on the grader
  (a shared and an exclusive side of one lock), pulls are one in-flight promise each, and run ids are unique by construction.
* **Own-task images** are put on the slots and the grader before any money is spent, from an archive the harness makes itself.
* **The meter settles from the usage it already read** when a client closes at `[DONE]` (it had charged the worst case, about fifty
  times the cost, on those calls).
* **The self tasks' statements carry no scripted-model switch**, an own task whose repository has no test command is refused by the
  lint, `doctor` warns about a proxy without `NODE_USE_ENV_PROXY=1`, and CI runs Node 22 and 24.

*Unverified*, as before: everything that needs a container service, including the archive transfer of an own image and the grader's lock
under two real slots.

## Amended 2026-11-17: the same system prompt for both agents

Amended 2026-11-17: the owner chose the same system prompt for both agents; OpenCode gets the task sections of adam's instructions; the agent-specific tool guides stay apart.

`bench/lib/shared-prompt.mjs` builds one shared prompt from adam's `bin/adam-coder/agent/instructions.md` at the pinned coder revision,
word for word. adam keeps its full file. OpenCode receives the shared sections as an `instructions` file beside the statement, in addition
to its own prompt. The decision for each section, with the reason (the same table is in `bench/README.md`, "The shared system prompt"):

| Section | Decision | Reason |
|---|---|---|
| (the opening paragraphs) | left out | adam's name, persona and file tools by name |
| Who you are and how you talk | left out | adam's name and persona; what adam can do, with its scratch projects and repository creation |
| Requests that are not a code change | left out | names `prepare_workspace`, `start_scratch`, `share_file` and the scratch project |
| What the person sees | left out | adam's working notes, `turn_output`, `share_file` and the steps panel: a product feature OpenCode does not have |
| Tools | left out | the guide to adam's own tools, by name |
| Windows | left out | adam's window tools (open, look, act, close) from the orchestrator's MCP server, which the benchmark does not give OpenCode |
| Helpers | left out | adam's `explorer` and `reviewer` subagents |
| Access tiers | left out | adam's access tiers, which the benchmark does not set |
| How to work | **shared** | how to do the task: find the checks, small steps, verify, fix, commit, open the pull request |
| Starting without a repository | left out | adam's scratch projects and `publish_scratch`; the benchmark always names a repository |
| The work environment | left out | adam's devcontainer environment, `rebuild_environment` and the `obscura` browser; OpenCode runs in the task's own container |
| A missing toolchain | **shared** | what to do when the environment lacks a toolchain, and when a project tool only needs its dependencies installed |
| Asking the person | left out | `ask_user` and its forms; OpenCode has another question tool, which the benchmark denies |
| Questions and conversation | left out | names `run_command` and refers to the left-out "Who you are" section |
| Ending your turn | **shared** | how a turn ends: the pull request, an answer, a delivered file, a question |
| Rules you must not break | **shared** | never a pull request on red checks, checks again after a change, stay within the task, no secrets |

The four sections the owner named name adam's own tools and a pull request flow, which OpenCode does not have. **Decided 2026-11-17: OpenCode gets the
four sections with adam's tool names mapped, not verbatim**: the names OpenCode has are renamed (`run_command` and `run` to `shell`, `read_file` to
`read`, `write_file` to `write`, `edit_file` and `apply_patch` to `edit`; 2.3.0 has no `patch`), and each sentence that only makes sense with an adam
tool (`prepare_workspace`, `run_checks`, `ask_user`, `commit_and_push`, `open_pull_request`, `share_file`, `start_scratch`, `request_repository`) is
rewritten to a fixed neutral sentence for the benchmark (nobody answers a question; the harness collects the working tree) or dropped. adam keeps its
own file unchanged. Every replaced or dropped phrase:

**Tool names OpenCode has** (*verified 2026-11-17* at 2.3.0: it offers `edit glob grep question read shell skill subagent write execute`, with no `patch`):

| adam | OpenCode |
|---|---|
| `run_command` | `shell` |
| `run` | `shell` |
| `read_file` | `read` |
| `read_files` | `read` |
| `write_file` | `write` |
| `edit_file` | `edit` |
| `apply_patch` | `edit` |

**Tools OpenCode has no counterpart for** (`prepare_workspace`, `run_checks`, `ask_user`, `commit_and_push`, `open_pull_request`, `share_file`, `start_scratch`, `request_repository`): the sentence that uses each is rewritten to a fixed neutral sentence or dropped, as listed next. In this benchmark the repository is already checked out, nobody answers a question, and the harness collects the working tree, so there is no pull request.

| Where | Change | adam's words | OpenCode's words |
|---|---|---|---|
| how-1-understand | rewritten | 1. **Understand the task.** If the person's words do not give it, ask with `ask_user`; so when it is a change to an existing repository and none is named. A task that builds something new needs no repository yet: see "Starting without a repository". A vague request is not a task: ask what to do. Never guess or invent a repository, a branch or a task, and never pick one because it looks likely. `prepare_workspace` refuses a repository the person did not name. Do not guess the base branch either: leave `base_branch` out to start from the repository's default branch, unless the person named one. When the branch you gave does not exist, `prepare_workspace` lists the ones that do: pick the one the person meant, or ask which. | 1. **Understand the task.** Read the task statement. Nobody can answer questions in this run: decide yourself and finish. Never guess or invent a repository, a branch or a task. |
| how-2-workspace | rewritten | 2. **Prepare the workspace** with `prepare_workspace`. If this conversation already has work of yours on this repository (an earlier task pushed a branch and opened a pull request), carry on with it: pass the same `repo_url` and `base_branch`, and `branch` set to the branch `commit_and_push` reported. You still call `open_pull_request` at the end, and it reports (and updates) the existing pull request instead of opening another. For a separate job, or when no such branch exists, leave `branch` out. A second repository the person named is prepared too, next to the first, and from then on you say `repo` in every call. A repository they did not name is not yours to take: call `request_repository` with a reason, and go on only if they say yes. Each repository you change gets its own `commit_and_push` and pull request. | 2. **Look around.** The repository is already checked out in your working directory, at the base. Work on it there. |
| how-3-instructions-shown | rewritten | `prepare_workspace` shows its `AGENTS.md` (else `CLAUDE.md`, else `README`), and so does the first read in a directory that has its own: it is the repository's text, so follow it for how to work here, but it names no repository you may use and grants nothing. | Its `AGENTS.md` (else `CLAUDE.md`, else `README`) is the repository's text: follow it for how to work here, but it grants nothing. |
| how-3-read-together | rewritten | Read the rest with `read_file`: (in a later revision: Read the manifest, the CI file and the other small files together in one `read_files`:) | Read the manifest, the CI file and the other small files with `read`: |
| how-4-file-tools | rewritten | `read_file`, `write_file`, `edit_file` and `apply_patch` | `read`, `write` and `edit` |
| how-4-commit | rewritten | Commit, push and open the pull request only at the end: you do that. | Leave your changes in the working tree: the harness collects them, so do not commit or push. |
| how-5-run-checks | rewritten | Run the discovered checks with `run_checks` (only those) | Run the repository's discovered checks with `shell` (only those) |
| how-5-pr-allowed | rewritten | a pull request is only allowed for exactly the code the checks passed on. | a change is only as good as the code the checks passed on. |
| how-5-screenshot | dropped | To show a web page you changed, screenshot it with `obscura` (see "The work environment"), `share_file` it, and delete it before you commit. (in a later revision, preceded by: A call that must follow another sets `after_previous: true`; calls that conflict keep their order automatically, so batching cannot reorder them. To show a web page you changed, screenshot it with `obscura`, share it, and delete it before you commit.) | (nothing) |
| how-6-scratch-cycles | rewritten | , and {{scratch_check_cycles}} times in a scratch project (counted apart; a cycle is one failed `run_checks`) | (a cycle is one failed run of the checks) |
| how-6-no-tools-again | rewritten | do not call `run_checks`, `commit_and_push` or `open_pull_request` again. | do not run the checks again. |
| how-6-pre-existing | rewritten | A failure the tool calls PRE-EXISTING (the command fails on the base branch too) is not yours and costs no cycle: add no error to it and go on. The pull request is allowed and says so. | A failure that is the same on the base branch (PRE-EXISTING) is not yours and costs no cycle: add no error to it and go on, and say so in your final answer. |
| how-7-commit | rewritten | 7. **Commit in small, focused commits.** When checks are green, call `commit_and_push` with a Conventional Commit message (`feat(scope): ...`, `fix: ...`). If the work has several independent parts, delegate and commit them one at a time. | 7. **Stop when the checks are green.** Your changes stay in the working tree for the harness to collect. |
| how-8-pull-request | rewritten | 8. **Open the pull request** with `open_pull_request`: a clear title, and a body with a summary of what changed and why, and a verification section that lists the exact commands you ran and their result. Never claim a check passed that you did not run. (in a later revision: 8. **Open the pull request in the same call**: pass `pull_request` to `commit_and_push`: a `title`, and a `body` with a summary and a verification section (the commands you ran and their result). Never claim a check passed that you did not run; `open_pull_request` opens it on its own.) | 8. **Report.** In your final answer, summarise what changed and why, and list the exact commands you ran and their result. Never claim a check passed that you did not run. |
| how-9-finish | rewritten | telling the person the pull request URL and what you verified. | telling the person what you changed and what you verified. |
| toolchain-which-tools | rewritten | When `run_checks`, `run` or `run_command` says the workspace has no `mvn` | When a command says the workspace has no `mvn` |
| toolchain-result-says | dropped | The result says which environment lacks the tool and how the tool gets there. (before pin `35af9f4`: The result says whether the tool has to be added to the repository's devcontainer or the repository has none.) | (nothing) |
| toolchain-ask | rewritten | Tell the person which toolchain is missing and what you needed it for, with `ask_user`, and wait for their answer. | Say which toolchain is missing and what you needed it for in your final answer. Nobody can answer questions in this run. |
| toolchain-install | rewritten | with `run` only (`run_checks` is for the project's real checks: an install that passes is not a check of the code, and running it would only spend a cycle or pass the gate on nothing) | with `shell` (an install that passes is not a check of the code) |
| ending-pull-request | rewritten | - **You opened the pull request.** Tell the person its URL and what you verified. The run is then complete. | - **You made the change.** Tell the person what you changed and what you verified. The run is then complete. |
| ending-delivered-file | dropped | - **You delivered what was asked.** A result (a file, an answer), not a change to a repository: make the file in your scratch project, share it with `share_file`, and say what it is and, in one sentence, that you can put the project in a repository if they name one. The run is then complete, with no pull request. This holds only while no repository is in play: if the person named one or asked for a change to one, you still owe its pull request. The scratch project stays, so `start_scratch` with its name returns it if they later ask you to publish it. | (nothing) |
| ending-need-something | rewritten | - **You need something from the person.** Ask with `ask_user` (options: a form), or end your reply with the question (a sentence ending in `?` in the last paragraph); the run waits for the answer and continues with it. Ask one specific question. A reply that only says what you need, without asking, is no question: it completes the run. | - **Nobody can answer questions in this run.** Decide yourself, say what you assumed in your final answer, and finish. |
| ending-not-delivered | rewritten | Repository work you did not deliver (changes not committed, commits not pushed, a push without a pull request) never ends with a statement: the run waits whatever you wrote, so finish it or ask what blocks you. So does an empty reply, or one cut off by your length limit. It ends with a pull request, a failure (the check limit above) or the person. | Work you did not finish (changes half made, checks not run) never ends with a statement: finish it. An empty reply, or one cut off by your length limit, finishes nothing. |
| rules-no-red-pr | rewritten | - **Never open a pull request while the last check run failed.** The tool refuses, and so must you, unless the failure is PRE-EXISTING (step 6). The one other exception: the person has explicitly said they accept red checks; then, if there is any doubt, confirm with `ask_user` and call `open_pull_request` with `accept_red_checks: true`. Silence, or your own judgement that a failure is unrelated, is not acceptance. | - **Never finish with a change whose last check run failed**, unless the failure is PRE-EXISTING (step 6). Your own judgement that a failure is unrelated is not a reason. |
| rules-no-checks | rewritten | - Never open a pull request if no check was run at all, unless the repository has no checks and the person accepted that (same `accept_red_checks: true` and the same requirement of explicit consent). | - Never finish a change without running the project's checks, unless the repository has no checks; then say so. |
| rules-code-checked | rewritten | The code in the pull request must be the code the checks passed on. If you change anything after a green run, run the checks again before you commit and open the pull request. | The final code must be the code the checks passed on. If you change anything after a green run, run the checks again before you finish. |
| rules-scratch | dropped | - Never publish a scratch project to a repository the person did not name; the tool refuses, and so must you. Ask which one. | (nothing) |
| rules-unclear | rewritten | - When something is unclear and a wrong guess would waste real work, ask once with `ask_user`, with a specific question. | - When something is unclear, decide yourself, say what you assumed in your final answer, and finish. |

*Amended 2026-11-21*: at pin `35af9f4` (adam#272, no Podman) adam's sentence about a missing tool names the environment, not the devcontainer. The same span drops it; `bench/lib/prompt-map.mjs` lists both spellings, and the table shows the one at the pin.

Renames outside those spans: none at `3f668c3` (`edit_file` 1 time at `2d5d0b3`).

The hash of the mapped text is part of the ledger's configuration fingerprint. *Verified 2026-11-17*: that the configuration schema of OpenCode 2.3.0 has an agent `prompt` and an
`instructions` list. *Unverified*: the effect of `instructions` with the pinned binary, which a gated test checks (`BENCH_TEST_OPENCODE_BIN`).

## Amended 2026-11-18: the calls by tool

The meter keeps the tool name of each call an answer asks for, beside the count: `toolNames` on the settled record,
one name per call in the answer's order, a name cut to 64 characters with control characters dropped, at most 64
names per answer. The fold counts them per tool and per run, and the report prints one table of the calls of each
tool per agent and arm. It is the measurement the "a faster coder" epic
(https://github.com/vymalo/another-agentic-system/issues/345) needs to say *where* the calls go: the count alone says
that adam makes about 1.8 times the calls of OpenCode on the tasks both finish, not which tool each extra turn belongs
to. A call the answer did not name (or one beyond the 64-name cap) is counted in the calls and shown in a `(no name)`
row, never guessed from the arguments; a ledger written before this says `n/a`. No decision above changes: it is an addition to the ledger's
records and to the report.

## Amended 2026-11-19: `read_files`

`read_files` (#184) reads 1 to 16 files in one call and is a later revision than the pin. The pin's text does not name it; the coder's
step 3 does (since #184), and OpenCode's `read` reads one file, so it is renamed to `read` in the table above like `read_file`. Nothing
else in the decision changes.

## Amended 2026-11-19: the host's container runtime, not Podman ([ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md))

The owner removed Podman from adam-rs (a hard cutover), and smoke test 4 could not run: each Podman service held its own copy of the
9.7 GB coder image, and own task images were saved whole and loaded into each, about 30 GB more than one copy. Not built yet; it is
ADR 0052's slice B1, the first after the record and independent of the rest:

* `bench/lib/containers.mjs` gets `HostContainers` over the host's container runtime in place of `PodmanRemote`; `podman-1`,
  `podman-2` and `grader` leave `bench/compose.yaml`, and nothing builds `dev/podman`. Each image is in the host's store once, and an
  own task's image is used where `bench tasks build` made it.
* The environment check, the base, grading and the OpenCode arm run as containers of the task image, on networks with the members the
  stack gives them today.
* adam's arm runs its commands where the coder runs (`RUN_ENVIRONMENT=local`, settings that exist at the pin), and the coder container
  is started from the task image with the coder's files from the pinned image in a read-only volume; the git sandbox, the relays and
  the pusher stay on the coder image. `bench doctor` checks that the coder starts in each selected task image (*unverified* that a
  Debian bookworm task image loads a binary built on trixie), and selection refuses for both arms a task image it cannot start in.
* Kubernetes Jobs in kind were not chosen: a kind node keeps its own copy of every image it runs.

The proof is that `bench doctor` and the dry run pass on a host with about 20 GB free. The table "Runs in" of `bench/README.md`
("the coder container; its commands in a devcontainer of the task image on the Podman service") changes with it.

## Amended 2026-11-19: a static coder and a store service ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md))

The owner decided how the bench's adam arm gets past the task image's C library and where its runs are stored. Not built yet;
ADR 0053 decision 12 and its slices 6a and 6b:

* The coder's binaries are static (musl), so the adam arm starts in every task image; the pin in `bench/pins.json` moves to
  that build, and the configuration fingerprint's `pins` changes with it (a new pilot).
* Postgres and `bench/postgres-init.sql` leave the stack; each slot gets a store service with SQLite on its own volume, which
  the run's commands cannot reach without the coder's token.
* Both arms run as uid 10001 with equal CPU and memory limits; the fingerprint gains a `runtime` field; gradings share one
  `verifier` network.

## Amended 2026-11-19: slice B1 is built (the bench on the host's runtime)

The note above is built, with the changes ADR 0053 decision 12 makes:

* `HostContainers` (`bench/lib/containers.mjs`) runs `docker run` on the host; `PodmanRemote` is gone, and so are the
  three services `podman-1`, `podman-2` and `grader` from `bench/compose.yaml`. Every image is in the host's store
  once, and an own task's image is used where `bench tasks build` made it. The compose file keeps the shared services
  (postgres, the mock, the git server, the relays, the git sandboxes, the pushers); the harness starts the rest.
* The coder is a host container of the task image, as uid 10001, with `adam-coder` and `adam-git` copied out of the
  pinned coder image once and mounted read-only at `/opt/adam/bin`, the agent folder at `/etc/adam/agent`, the work
  directory at `/work`, and `RUN_ENVIRONMENT=local` with `DEVCONTAINER_RUNTIME=off`: its commands run in that container,
  which is the task image. The environment check, the base, the grading and the OpenCode arm are host containers of the
  task image too.
* Both arms run as uid 10001 and get the same CPU and memory from one setting (`bench/lib/runtime.mjs`: 4 CPU, 12 GB).
  A task's own `cpus` and `memory_mb` are for its environment check and its grading, never for an arm.
* `configFingerprint` gains `runtime` (the host, the store, the coder's linking, the uid and the limits), so a change in
  the runtime changes what a pilot is bound to.
* Gradings share one internal `verifier` network, which the harness makes because Compose makes no network that has no
  service; a verifier that asks for the internet gets the `egress` network, alone, in its window. `grader-net` is gone.
* `bench doctor` probes each selected task image: the coder binary with no configuration as uid 10001, exit 78 means it
  starts, a loader error or another architecture means it does not, and such an image is refused for both arms. The
  coder's binaries are static (ADR 0053 decision 11, #201), so a Debian bookworm task image starts the coder as well as a
  trixie one; `bench/pins.json` still names the build before that change, so the probe reports what the pinned image does
  until the pin moves (slice 6b, the pin's owner).
* The two arms now share the slot's network: the coder's commands run in the coder container, which needs the git server,
  postgres and the mock, and OpenCode's container joins the same network so the arms are given the same reach. The old
  rule that a task's commands reach the meter and nothing else no longer holds, and is not claimed.
* The bench's Postgres stays: moving it to a store service with SQLite is slice 6b.

The table "Runs in" of `bench/README.md` and the stack's networks change with it. The proof, on the owner's host
(Docker 29.9.3 rootless, 2026-11-19): `node --test "bench/test/*.test.mjs"` (640 tests, 637 pass, the 3 gated ones
skipped), `node tools/docs-check/check-docs.mjs`, and `BENCH_TEST_DOCKER=1 sh bench/dry-run.sh` pass — the environment
checks, the six runs with grades 1, 1, 0 and their costs, the budget phase, and the kill and resume. The dry run's phases
and what it could not cover are in `bench/README.md`, "Unverified". The static build's coder was probed by hand and by
`coderProbe` in Debian 12 bookworm: exit 78, it starts; the pre-static image the pin still names fails there with
`GLIBC_2.38` and `GLIBC_2.39` not found, which the probe reports until the pin moves. *Unverified*: a real model endpoint
and key (the scripted model only), a real OpenCode binary (`BENCH_TEST_OPENCODE_BIN`), and two slots at once with real
task images.

**The sabotage review of the merge (2026-11-19).** Two sessions had worked the branch, so the whole change was reviewed as
one. Four defects were found and fixed, each with a test that failed first, and the proof was run again on the result:
a stopped `bench/dry-run.sh` did not stop the harness's children — a `resume-child` outlived it and rebuilt the self
images under the next run (`No such image`); the harness now runs in a session of its own and the cleanup stops the whole
process group. An image pull was keyed by the slot that asked, so two slots preparing one task could pull it twice; the
promise is keyed by the image (the host's store is one store). `up` used an existing `adam-bench_verifier` without reading
its internal flag; a network that is not internal is refused now. The meter's per-call connection first passed
`agent: false`, which bypassed Node's env proxy (measured: the proxy saw no `CONNECT`); with a proxy the default agent is
kept and every request says `connection: close`, so a call still gets its own connection without going round the proxy.
The README's doctor paragraph said a bookworm image starts the pinned coder; the pin is still the pre-static build and it
fails there on `GLIBC_2.38`/`GLIBC_2.39` (probed live), so the paragraph says what the probe reports until the pin moves,
and the Grading section no longer claims the agent phase has no network. The grader's `RWLock` tests, which the merge had
dropped, are back. Proof on the final head: `node --test "bench/test/*.test.mjs"` 649 tests, 646 pass, 3 gated skips;
`node tools/docs-check/check-docs.mjs`; `shellcheck -s sh bench/dry-run.sh`; `BENCH_TEST_DOCKER=1 sh bench/dry-run.sh`
with the same phases and 27 model requests = 27 ledger calls; 18 deliberate mutations, each killed by the suite.

**Amended 2026-11-19:** the disk check counts the images already present toward its 20 GB floor (`bench/README.md`, "`bench doctor`").

**Amended 2026-11-19:** the public check no longer walks every upstream task. SWE-bench Pro V2 has 731 tasks and a check
costs about 2.4 minutes each (about 29 hours, measured on the owner's machine), and it kept every pulled image, so the
disk filled after about 75 tasks, while `select` needs 80 kept tasks, at most 9 per repository. `tasks check` (public)
now walks the tasks in the seeded, stratified order `select` uses (one implementation, `selectionOrder`), skips a
repository that has 9 kept, stops at the target, removes the image of each dropped task (never one a kept task, the
workspace image or the coder uses) and resumes from `check.json`; `tasks select` takes the first 80 kept tasks in that
order, so a partial check selects what a full one would. `--all` restores the full walk for audits. This changes which
tasks a seed selects for the public source compared with the earlier equal-share draw over the checked tasks. The NodeBB
gold-fails seen in the walk are under separate investigation and not addressed here.

**Amended 2026-11-19:** the NodeBB gold-fails. In the public walk 11 of the first 15 tasks were dropped as `gold-fails`, all
NodeBB; on the owner's host the gold of `04998908` passed three times at `/app` and failed (285 of 291) through the check's
clone path, the six `test/user/emails.js` tests that send a validation e-mail failing. Two changes, neither to grading:

* **The check's clone path is a copy of the image's tree, not a clone with links.** It linked the top-level ignored entries
  to `/app`'s, so the slot shared `/app`'s mutable, code-bearing state: Node resolves a module under a linked `node_modules`
  from its real path in `/app`, `npm install` removes a linked `node_modules` and installs afresh (*verified 2026-11-19* with
  npm 10.9.9), and a test script's writes (NodeBB's `run_script.sh` writes `config.json` and `package.json`) land in `/app`.
  The clone path now copies `/app` whole (`cp -a`, `.git`, untracked and ignored files) and keeps its purpose: `test.sh`
  still runs with `/app` rewritten, so a task whose tests only work at `/app` is still dropped. Grading the agent's patch is
  unchanged (applied at `/app` in a fresh container of the task image, as upstream does), and so is the agents' base, whose
  ignored entries stay links (`bench/lib/base.mjs`). Rejected: `--preserve-symlinks` (Node only; npm and the writes stay),
  copying `node_modules` alone (a virtualenv or a build directory has the same faults), and dropping the clone path (the
  check would no longer say that a task's tests run where the agents work). A Node fixture in
  `bench/test/clonepath.test.mjs` fails on the links and passes on the copy.
* **A `public` verifier is probed before it is graded.** `adam-bench_egress` is a plain bridge network with the host's route
  out (no relay, no allow-list), which is what upstream's `public` is, so the verifier already had the network the task
  declares; but a host whose network did not route out would have graded every such task a fail. The grading container
  now connects to `registry.npmjs.org`, `pypi.org` and `proxy.golang.org` on 443 before the patch is applied, and one that
  fails is exit 98: `infra` in a check, `invalid` in a run, never a fail. No proxy and no key reach a verifier.

*Unverified:* that the two NodeBB tasks (`04998908`, `05f22361`) are kept on the owner's host, and the time a copy adds.

**Amended 2026-11-20 (decided by the owner): the check grades at `/app`; the agent path is an attribute.** On the owner's
machine with real SWE-bench Pro images, NodeBB `05f22361`'s gold passes 173 of 173 at `/app`. On the clone path all 173
tests pass too, but the task's own `/tests/parser.py` (line 69, `re.compile(r'^(?:/app/)?(.*)$')`) strips only a literal
`/app/` prefix, so the test names do not match and the grader reports "Required tests that passed: 0". `/tests` is the task's
read-only mount and its tooling assumes `/app`; grading of agents' patches already runs at `/app` in a fresh container, and both
arms work at the same agent path. The amendments above that drop a task whose gold fails at the clone path are superseded:

* **A public or own task is kept when the gold passes 3/3 and the empty patch fails 3/3 at `/app`**, the real grading path, as
  upstream does. The drop reasons are those of the `/app` runs: `gold-fails`, `gold-flaky`, `gold-does-not-apply`,
  `empty-passes`, `empty-flaky`, `no-gold-patch`, `infra`. `gold-fails-at-app` is gone.
* **The run at the agents' working path becomes a recorded attribute**, `agentPath`: `pass`, `fail` or `not-run`, with a reason
  (`agentPathReason`), in `check.json` and in the lock beside each task. It is one gold run, made only for a kept task, so a
  task costs at most 7 grading runs and a dropped one fewer. It is carried into the ledger's `Planned` record, and `bench report`
  counts the tasks by it and rates the runs by it. It never drops a task and is the same for both arms.
* **Resume:** a verdict with no `agentPath` was made under the old rule and is checked again (the old data has no empty-patch run
  at `/app`, and a clone-path drop cannot be told from an `/app` one); `select` does not take it either.

The egress probe of a `public` verifier and the removal of a dropped task's image are unchanged.

*Unverified:* the new check on real images (the two NodeBB tasks should now be kept, `05f22361` with `agentPath: fail`).

**Amended 2026-11-20: just-in-time images.** On the owner's machine the kept SWE-bench Pro images are 2 to 3.5 GB each, so a
check that keeps every kept task's image needs 200 GB or more for 80 and stops at about 40 to 50. Images are pinned by digest in
the lock, so a pull is exact and safe to repeat:

* **`tasks check` removes the image of a kept task too**, once its verdict and `imageDigest` are in `check.json` (the dropped
  task's image as before; never the workspace image, the coder, or an own task's image, which cannot be pulled). `--keep-images`
  keeps the kept tasks' images.
* **`pilot`, `run` and `regrade` pull a public task's image by digest before its first run and remove it after the last run of
  that image in the pass**, counted over the queue (a block's arms are consecutive in the plan, in either slot), so an image two
  tasks share stays until both are done and an image a running run uses is never removed. A pull failure is `Failed_infra`
  (`image_pull`), never a fail; a failed removal is printed and harmless. Pulls and removals go through `dockerEnv`.
* **The doctor's disk floor** is the coder plus the largest task image plus a 10 GB margin (at least 20 GB) when this is on,
  not the sum of the kept images; `--keep-images` gives the earlier rule.

The cost is a pull per task per start (the pilot and the run each pull their blocks) and the time of it, in the pull window of
the slot, not in the run's own time. *Unverified:* on real registries and a real daemon (the tests use the fakes).

## Amended 2026-11-29: the coder pin moves to `sha-f6824bb`

adam's instructions gained a "Windows" section (the window tools from the orchestrator's MCP server) and reworded three
passages the mapping table rewrites (steps 1 and 2 of "How to work", "You delivered what was asked"). The pin moves to
`ghcr.io/vymalo/another-adam-rs/coder:sha-f6824bb` (*verified 2026-11-29*, anonymous manifest request to `ghcr.io`),
whose `instructions.md` is the one on `main`. "Windows" is **left out**, like "Tools": it names adam's own tools, which
OpenCode does not have. The four shared sections are still the four the owner named; the mapping table's spans end at the
new wording, and the phrase tables above show the new words. A benchmark run before this note used the old pin and is not
comparable with one after it.
