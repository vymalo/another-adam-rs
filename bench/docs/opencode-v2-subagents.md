# The bench: OpenCode V2 background subagents

Part of [OpenCode V2](opencode-v2.md).

V2 runs subagents in the background by default. The choice: **leave them on and let `run` wait for them.** `run` ends only when they are done, so the patch is the work of all of them. The container's time limit (50 minutes) is the only bound, as for adam, and a run killed at it is `timeout`. Turning subagents off would take away a tool adam has too (`explorer`, `reviewer`) and compare a handicapped agent.

The cost is counted as for adam: the meter counts every call of every session.

* OpenCode's own stream shows the main session only, so `selfReported` is lower than the meter's when subagents work. The export has them.
* `selfReported.input` includes cached tokens, as the meter's and adam's do (OpenCode's `tokens.input` leaves cache reads and writes out; the driver adds them back). The meter's cost is the source of truth.
* OpenCode retries a refused call, so the harness watches the meter and ends the container itself (`budget_hit`).
* A run that hits the time limit or a refusal ends the same way for both agents. First a polite stop (SIGTERM; `CancelTask`), then the cancel grace, then a forced stop. OpenCode's stderr is capped at 1 MiB in the container.
