# The bench: the owner's steps

Part of [the runner, the pilot and the run](the-runner-pilot-and-run.md). Each step reads what the one before wrote.

| Step | Command | What it does |
|---|---|---|
| 1 | `bench doctor --start` | the machine, the stack, the host runtime, the coder in each selected task image |
| 2 | `bench tasks fetch`, `mine`, `build`, `check`, `select` | the tasks and the two lock files ([tasks](tasks.md)) |
| 3 | `bench pilot [--blocks 5]` | the first blocks (five blocks of two agents and two arms are 20 runs), each run reserving `perRunBudgetUSD`; prints the projection and writes `$BENCH_HOME/pilot-budget.json` (not confirmed). Refuses a `--blocks` that cannot give 3 finished runs in each arm, and a cap that cannot hold one block |
| 4 | `bench confirm [--over-cap] [--censored]` | the owner's yes, after reading the projection. `--over-cap` accepts a projection above the cap; `--censored` a budget guessed from pilot runs that hit their budget |
| 5 | `bench run` | the full run; ends by writing `$BENCH_HOME/report.md` |
| 6 | `bench regrade` | only if some grades are `invalid` (the grader failed, not the agent) or a run was left in `Grading`: grades again from the saved patch. A patch that is gone or changed is refused, never turned into a fail |
| 7 | `bench report [--show-model-id]` | the report again from the ledger, at any time |

[The report](the-report.md) says what `report.md` holds. A run that ended `completed` is never a pass by itself: grading is the hidden tests.
