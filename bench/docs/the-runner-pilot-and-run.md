# The bench: the runner, the pilot and the run

Part of the [bench guide](../README.md).

## The runner

`lib/runner.mjs` takes one planned run through the states of the diagram above, one ledger record for each, with one slot
at a time. The slot's containers are reaped and its work directory emptied first; the agent is stopped, and that is confirmed, before its
tree is read; **the meter's record decides whether the run is the agent's or the infrastructure's** (`lib/classify.mjs`): a run in
which the agent made no model call, in which more than two calls (or the last one) failed upstream, in which the coder did not run the
task's image (adam), in which the coder reported an external cause, or that could not be stopped, is `Failed_infra` (tried
again, then left out of the rates), never a fail. Grading runs as a host container of the task image, on the `verifier` network. `runPlan` first reads the ledger (`resumeActions`), so a start after a kill runs what is left: a `Done` run is not
repeated, an interrupted one starts again from scratch (its first attempt's spend stays as waste), a `Grading` one is graded
again from its saved patch. When a step of a run fails in the infrastructure, the full stderr of the command (capped at 64 KiB, the run's secrets taken out) is `runs/<run>-a<n>/prepare-stderr.txt`, and the ledger line keeps one short summary that includes git's `fatal:` line. The patch is written to `runs/<run>-a<n>/model.patch` under the results directory before grading. A
verifier that needs the internet gets the `egress` network for the window of its grading. `runPlan` is one run at a time; the blocks and the slots are `lib/schedule.mjs` ("Pilot and run").

## Pilot and run

The owner's runbook. Each step reads what the one before wrote; nothing past `confirm` starts without the owner.

| Step | Command | What it does |
|---|---|---|
| 1 | `bench doctor --start` | the machine, the stack, the host runtime, and the coder in each selected task image |
| 2 | `bench tasks fetch`, `mine`, `build`, `check`, `select` | the tasks and the two lock files ("Tasks") |
| 3 | `bench pilot [--blocks 5]` | the first blocks of the plan (five blocks of two agents and two arms are 20 runs), each run reserving `perRunBudgetUSD`; prints the projection; writes `$BENCH_HOME/pilot-budget.json` (not confirmed). Refuses a `--blocks` that cannot give 3 finished runs in each arm, and a cap that cannot hold one block |
| 4 | read the projection, then `bench confirm [--over-cap] [--censored]` | the owner's yes; `--over-cap` accepts a projection above the cap, `--censored` a budget guessed from pilot runs that hit their budget |
| 5 | `bench run` | the full run; ends by writing `$BENCH_HOME/report.md` |
| 6 | `bench regrade` | only if some grades are `invalid` (the grader failed, not the agent), or a run was left in `Grading`: grades them again from the saved patch; a patch that is gone or changed is refused, never turned into a fail |
| 7 | `bench report [--show-model-id]` | the report again from the ledger, at any time |

```mermaid
sequenceDiagram
    autonumber
    participant O as owner
    participant C as bench (lib/run-cli.mjs)
    participant P as plan (lib/plan.mjs)
    participant S as schedule (lib/schedule.mjs)
    participant R as runner (lib/runner.mjs)
    participant B as budget (lib/budget.mjs)
    participant L as ledger (lib/ledger.mjs)
    O->>C: bench pilot
    C->>P: blocks of the selected tasks, seeded
    C->>S: the first 5 blocks, 2 slots
    loop each run, in block order
        S->>R: advance the run in a free slot, after its whole block fits under the cap (lib/cap.mjs)
        R->>L: state records, calls, Done with the grade
    end
    C->>B: the pilot's costs, p95 of each arm times 1.5, the projection
    B-->>O: projection and pilot-budget.json (not confirmed)
    O->>C: bench confirm
    O->>C: bench run
    C->>B: refuse unless confirmed for this configuration, pins and locks
    C->>S: every block again under the confirmed budgets, the pilot is reported apart
    S->>R: advance, reserving the confirmed budget of the arm
    C->>L: report.md from the ledger (lib/report.mjs)
```

```mermaid
stateDiagram-v2
    [*] --> NoBudget
    NoBudget --> Proposed: bench pilot writes the proposal
    Proposed --> Confirmed: bench confirm
    Proposed --> NoBudget: bench pilot again
    Confirmed --> Running: bench run
    Confirmed --> NoBudget: configuration, pins or locks changed
    Running --> Running: killed, started again; only interrupted runs are redone
    Running --> Ended: every run Done, or the cap reached
```

The states are those of `lib/budget.mjs` (`proposalBody`, `confirmProposal`, `requireConfirmed`); a new `bench pilot`
deletes the file first, so an old yes never covers a new pilot.

* **One configuration, one ledger (`lib/budget.mjs`, `configFingerprint`).** Every run of the ledger carries the fingerprint of the
  configuration it was made under: the model id, prices, arms, limits, context window, pins, the two lock files, `tasks.seed` and
  `tasks.selfRepo`. `pilot`, `confirm`, `run` and `regrade` refuse a ledger that holds runs of another one, naming the fields that
  changed, and say to use a new `BENCH_HOME`: runs of two configurations are never pooled, and a pilot never re-reads runs made
  under another. `concurrency` is left out (it changes wall time, not what a run is given), and so is the endpoint (the same model
  elsewhere) and the cap (a bound on spend, checked again at every `run`). Each field is an HMAC under `$BENCH_HOME/digest.key`
  (0600), so no file holds a hash of the model id that a guess could be tested against.
* **Blocks (`lib/plan.mjs`).** A block is one task through all four cells (two agents, two arms). The tasks are shuffled with the
  seed of the configuration (`tasks.seed`); the cells of a block follow a cyclic Latin square, so in each round of four blocks
  every cell stands at every position once. A run id is `<task>.<agent>.<arm>`: a plain id is kept, any other is sanitised, cut
  and given a short hash of the whole id, and `.agent.arm` is never cut; two runs with one id are an error. The longest run id is
  `RUN_ID_MAX` (128, in `lib/plan.mjs`), which the ledger and the OpenCode driver accept; a container name, which Docker
  limits to 63, is derived from the id by a hash and never refused. A task's `source` is
  `public`, `own`, or `own-self` (an own task from `tasks.selfRepo`, adam-rs itself), and the report keeps the three apart.
* **The pilot is not part of the results.** It is the first blocks of the plan, as runs with the prefix `pilot.` and the phase
  `pilot`, under the configuration's per-run budget. `bench run` runs **every block again** under the confirmed budget of each arm;
  the pilot's results are in the report's "Pilot" section and in no rate, pairing or cost per run. The projection includes those
  re-runs, and the cap counts the pilot's spend.
* **Slots and whole blocks (`lib/schedule.mjs`).** `concurrency` slots (two by default, at most the stack's two), one run each.
  Before the first run of a block starts, the **whole block** is held: the budgets of its runs must fit under the cap with what is
  spent, what is reserved and what other started blocks still hold. A block that does not fit while other runs are active waits
  for one to end (a reservation is a ceiling: what a run did not spend is free when it closes); one that does not fit with nothing
  to wait for ends the schedule and is not even planned, so a stop at the cap leaves whole blocks, and a later `bench run` with a
  higher cap starts at the first block left (`NotStarted` is not final). Starting is one at a time, in order, with the check and
  the reservation of the first run together, so two slots cannot both take the last of the budget; `lib/cap.mjs` refuses a second
  one anyway. After an infrastructure stop a block can be incomplete; the report rates only tasks that have a finished run in every
  cell, and lists the others under "Incomplete blocks".
* **Budget (`lib/budget.mjs`).** Before the pilot a pilot run reserves `perRunBudgetUSD`. After it, an arm's budget is the larger of
  1.5 times the 95th percentile (nearest rank) of what its finished pilot runs cost plus the largest worst case of a single call
  the arm's pilot saw, and twice that worst case: a run is refused a call that would not fit, so a budget under one worst case
  could not make a call. The proposal shows the p95, the floor and which one won. If a pilot run of an arm ended `budget_hit`, its
  cost is a ceiling and the p95 is censored: the proposal says so and `bench confirm --censored` accepts it on purpose. The
  projection (spent so far, the expected spend by the mean, the plan with a 20 % margin, and the worst case if every run used its
  whole budget) is checked against the **live** cap at every `bench run`; above it, `--over-cap` was needed twice. An arm needs
  three finished pilot runs, so `--blocks` is at least 2, and a cap that cannot hold one block of the pilot is refused before
  anything starts.
* **Resume.** `bench run` again after a kill: `resumeActions` (`lib/ledger.mjs`) turns what was in flight into `Interrupted` (its
  reservation is freed before anything starts; what it spent stays as waste) and then `Planned`, a `Grading` run is graded again,
  a `Done` run is skipped. The scheduler goes over the plan again (at most three passes) so a run that failed in the
  infrastructure is tried again, as often as the ledger allows.
* **Task images and the grading (`lib/images.mjs`, `lib/stack.mjs`).** A pull of an image is one in-flight promise for each image,
  so two slots never pull the same one twice. A grading that needs the internet is **alone** in its window: gradings take the
  shared side of one lock and a window the exclusive side, so no grading of an agent's patch ever has a route out and
  two windows never overlap. An own task's image is built where `bench tasks build` ran, in the host's store; a start
  checks that every own image is there **before anything is spent**, and a regrade makes the task's image present first.
* **Task images just in time (2026-11-20).** A public task's image is on the disk only while its runs happen. Before a task's
  first run in a pass the harness pulls it **by digest** (the lock's) if it is not in the host's store, once however many slots
  ask; the reference carries the digest, so a present image is the pinned one. When the last run of an image in the pass ends,
  every queued run of it done and none open (a block's arms run back to back, in whatever slot; two tasks that share an image
  hold it until the last run of either), the schedule calls `releaseImage` and the image is removed (`docker image rm`, no
  force). It is never removed while a run uses it, never for the coder, the workspace image or an own task, and a removal that
  fails is printed (`image not removed`) and changes nothing. A pull that fails is `Failed_infra` with the reason `image_pull`
  for that run (tried again, never a fail). `bench pilot` and `bench run` are separate starts: the pilot releases its blocks'
  images when it ends and `run` pulls them again. `regrade` pulls and releases the same way. **`--keep-images`** (on `pilot`,
  `run`, `regrade`, `doctor`, and `tasks check`) keeps every image, as before. Pulls and removals go through `dockerEnv`: no model
  key and no proxy variable reaches `docker`.
* **The end.** `report.md` has, for each agent and arm, the resolve rate with its Wilson interval and how many runs of the cell are
  left out, the paired differences, cost per run, per **resolved** task, and per resolved task with every run of the cell (waste
  included), the spend on unsolved runs, tokens (input, cached, cache write, output), the cache-hit rate (cached over input, all
  attempts), wall time, infrastructure failures, and the refused entries; public, own and adam-rs's own tasks are separate rows.
  A run that ended `completed` is never a pass by itself: grading is the hidden tests.
