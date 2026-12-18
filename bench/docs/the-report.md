# The report

Part of the [bench guide](../README.md). `bench report` writes `report.md` from the ledger.

It shows:

* pass rates with Wilson intervals, and paired differences (exact McNemar, seeded bootstrap);
* splits by source (`public`, `own`, `own-self`) and language;
* cost per run and per solved task, tokens, cache-hit rate, time, calls;
* infrastructure failures, excluded and flaky runs;
* what it does not claim.

Every cost, token and call figure sums **all attempts** of a run. Only `Done` runs count in the rates. Runs in `StoppedByCap`, `Failed_infra`, `NotStarted` and any other state are left out and listed with what each wasted. More `Done` runs for one task, agent and arm than `repeats` allows is an error that names them. Pipes and line breaks in a cell are escaped.

With `repeats` above 1, a cell holds that many runs of the task. The `Runs` column is the count behind the rate. The repeats of one task are not independent, so the interval is indicative.
