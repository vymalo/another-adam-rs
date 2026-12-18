# Resume

Part of the [bench guide](../README.md). `resumeActions` reads the ledger.

| Run state | On resume |
|---|---|
| `Done`, `StoppedByCap` | never repeated |
| `NotStarted` | planned again by a start with room under the cap |
| `Reserved`, `Preparing`, `Running`, `Collecting`, `Interrupted` | starts again from scratch |
| `Grading` | graded again, never run again |
| `Failed_infra` | retried twice, then given up |

**A failure that a retry cannot change** is `final` at once, left out like the third interruption. Examples: a clone the task image's git cannot read, a base that fails its marker twice, a run id a driver refuses (`PermanentError` in `lib/errors.mjs`).

A run is allowed **at most two interruptions**. The third time it ends `Failed_infra` for good (`final`), so an interrupted run is not paid for on every restart. The report lists such a run among those left out, with its wasted spend.
