# The bench: how the harness polls adam

Part of [the agents](the-agents.md). `lib/a2a.mjs`.

The bearer is in a private field of the client. It is in no log line, error, result or saved file (the saved task is redacted of it and the run's token). Every request has a 15 s timeout.

**Polling decides.** The `SendStreamingMessage` stream is read only for latency and per-call usage.

* A task that is `input-required` gets one fixed reply in the same task: `Nobody can answer questions in this run; decide yourself and finish.` It is sent once, when the state first parks. A slow answer never triggers it.
* The harness sends `CancelTask` on the second park (a new status timestamp), at the 50-minute time limit, or when the meter refuses a call. It then waits the configured cancel grace and stops the coder. The run is collected only after that stop is confirmed.

Exits: `done`, `failed`, `canceled`, `rejected`, `timeout`, `budget_hit`, `stopped_by_cap`, `input_required`, and `infra`. `infra` is six polls in a row failing, or a task that wants a sign-in (`auth-required`). The run is `Interrupted`, then `Failed_infra`, and tried again at the next start.

## The final tree

First the coder is removed and the containers it started are reaped, and both are confirmed. Then the run directory of the emptied work directory is read as a tar stream into a directory the harness owns. That becomes the patch. The pushed `agent/<run>` branch is the cross-check (`crossCheckBranch`).
