# `schedules/v1`: pause and resume

**Draft.** The owner has not accepted this amendment. The agent serves it; the orchestrator's side is in its own repository.
URI, card and activation: [the schedules entry](extensions/schedules.md).

A caller that activated the extension sends `metadata[URI] = {"op": ..., ...}` on a message. No run starts. The answer is a
`completed` task with a `schedules` artifact.

| `op` | Takes | Data part of the answer |
|---|---|---|
| `create` | one of `cron`, `at`, `after`; `timezone`; `prompt` | `{"schedule": {..}}` |
| `list` | nothing | `{"schedules": [..]}` |
| `pause` | `id` | `{"paused": "<id>"}` |
| `resume` | `id` | `{"resumed": "<id>"}` |
| `delete` | `id` | `{"deleted": "<id>"}` |

The card's `params` carry `"pause": true`; a client calls `pause` and `resume` only when it reads that.

Rules (pause, resume, idempotence, ownership, storage) and tests: [rules](schedules-v1/rules.md).
