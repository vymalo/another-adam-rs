# The bench: slots, whole blocks and resume

Part of [the runner, the pilot and the run](the-runner-pilot-and-run.md).

## Slots and whole blocks

`lib/schedule.mjs`. `concurrency` slots (two by default, at most the stack's two), one run each. Before a block's first run starts, the **whole block** is held. The budgets of its runs must fit under the cap, with what is spent, reserved, and held by other started blocks.

* A block that does not fit while other runs are active waits for one to end. A reservation is a ceiling: what a run did not spend is free when it closes.
* A block that does not fit with nothing to wait for ends the schedule and is not planned. A stop at the cap leaves whole blocks. A later `bench run` with a higher cap starts at the first one left (`NotStarted` is not final).
* Runs start one at a time, in order, with the check and the first reservation together. So two slots cannot both take the last of the budget. `lib/cap.mjs` refuses a second one anyway
* After an infrastructure stop a block can be incomplete. The report rates only tasks with a finished run in every cell and lists the others under "Incomplete blocks".

## Resume

`bench run` again after a kill: `resumeActions` (`lib/ledger.mjs`) turns what was in flight into `Interrupted`, then `Planned`. The reservation is freed first. What the run spent stays as waste. A `Grading` run is graded again from its saved patch. A `Done` run is skipped. The scheduler goes over the plan at most three times, so an infrastructure failure is tried again.
