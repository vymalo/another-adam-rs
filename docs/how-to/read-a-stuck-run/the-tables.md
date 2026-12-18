# Read a stuck run: the tables

Part of [read a run's state when it is stuck](../read-a-stuck-run.md).

The store's tables have the prefix `adam_` (PostgreSQL, SQLite; MongoDB has collections of the same names):
[Data: the run store](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/architecture.md#data-the-run-store).

| Table | One row is | Read it for |
|---|---|---|
| `adam_runs` | a run | `status`, `wake_at`, `sched_at`, `lease_owner`, `lease_until`, `owner`, `version`, `updated_at`; the head holds the error and output |
| `adam_journal` | a recorded step | the last `name` and `recorded_at`, and whether it was `ok` |
| `adam_push` | a task's webhook | `state` and `last_error`, when a client was never told |
| `adam_body` | a transcript message | rarely: the history's length |
| `adam_meta` | the schema version | after an upgrade |

Read them, never write them: a hand-edited row skips the version check that keeps two workers from both winning. To
end a run, cancel the task; to send it on, deliver a message.

![A worker claims, steps and commits; another takes over a dead worker's run](a-runs-life.svg)

A run is runnable (leased: being worked; no lease or expired: waiting for a worker), parked (a timer, or a message),
done, or failed. A parked run with no timer waits for a message and never becomes due by itself.
