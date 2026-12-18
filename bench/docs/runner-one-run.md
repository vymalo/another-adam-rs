# The bench: one run in the runner

Part of [the runner, the pilot and the run](the-runner-pilot-and-run.md).

`lib/runner.mjs` takes one planned run through the states of [a run](how-a-run-goes.md), one ledger record each, one slot at a time. First the slot's containers are reaped and its work directory emptied. The agent is stopped, and that is confirmed, before its tree is read.

**The meter's record decides whether a run is the agent's or the infrastructure's** (`lib/classify.mjs`). The run is `Failed_infra` (tried again, then left out of the rates), never a fail, when:

* the agent made no model call;
* more than two calls, or the last one, failed upstream;
* adam's coder did not run the task's image;
* the coder reported an external cause;
* it could not be stopped.

The patch is written to `runs/<run>-a<n>/model.patch` before grading. Grading runs as a host container of the task image on the `verifier` network. A verifier that needs the internet gets `egress` for the window of its grading.

When a step fails in the infrastructure, the full stderr (capped at 64 KiB, the run's secrets taken out) is `runs/<run>-a<n>/prepare-stderr.txt`. The ledger line keeps one short summary with git's `fatal:` line.

`runPlan` reads the ledger first (`resumeActions`): see [resume](pilot-slots-and-resume.md). It runs one run at a time; blocks and slots are `lib/schedule.mjs`.
