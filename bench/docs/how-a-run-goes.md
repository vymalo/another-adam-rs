# How a run goes

Part of the [bench guide](../README.md).

![A run. The harness reserves budget. Each model call goes through the meter and is recorded in the ledger. The harness collects the patch and the grader scores it three times.](img/a-run.svg)

The base of the task, the stack and the agent: [the agents](the-agents.md). The ledger feeds the report ([the report](the-report.md)).

## The states

![The states of a run: Planned, Reserved, Preparing, Running, Collecting, Grading, Done, and the side states.](img/run-states.svg)

The transitions are `TRANSITIONS` in `bench/lib/ledger.mjs`, which refuses any other. `lib/runner.mjs` drives a run through them. Resume rules: [resume](resume-the-ledger.md).
