# `schedules/v1`: pause and resume

**Draft.** The owner has not accepted this amendment. The agent serves it; the orchestration layer's side is in its own
repository. The extension itself (URI, card, activation) is in [the extensions page](extensions.md).

A caller that activated the extension sends `metadata[URI] = {"op": ..., ...}` on a message. The call starts no run. The
answer is a `completed` task with a `schedules` artifact, whose data part is in the last column.

| `op` | Takes | Data part of the answer |
|---|---|---|
| `create` | one of `cron`, `at`, `after`; `timezone`; `prompt` | `{"schedule": {..}}` |
| `list` | nothing | `{"schedules": [..]}` |
| `pause` | `id` | `{"paused": "<id>"}` |
| `resume` | `id` | `{"resumed": "<id>"}` |
| `delete` | `id` | `{"deleted": "<id>"}` |

## The card

The `params` of the `schedules/v1` entry carry `"pause": true`. A client calls `pause` and `resume` only when it reads
that value. Any other value, or no `params`, is no declaration.

## Rules

- **Pause** stops the schedule firing. It keeps the schedule and its timetable. A slot that falls while the schedule is
  paused never fires and is not counted as missed. A run already fired goes on.
- **Resume** arms the first slot **after the moment of the call**. A one-time schedule (`at` or `after`) whose time
  passed while it was paused is spent without firing: it is no longer listed, and its id answers `invalid params`.
- Both are idempotent. Pausing a paused schedule, or resuming one that is not paused, answers the same data and changes
  nothing.
- An id that does not exist, that is spent, or that is another caller's (or another person's, with the person gate on) is
  `invalid params`, as for `delete`.
- A record in the `create` and `list` answers carries `"paused": true` while the schedule is paused. Absent means not
  paused. A paused record has no `next`.
- The pause is part of the schedule's stored run, so it survives a restart. The store gains no method: `pause` and
  `resume` are messages to the scheduler run (`adam.schedule.pause`, `adam.schedule.resume`, payload
  `{"at": <time of the call>}`), applied on its next step. `list` reads the messages not yet applied, so a pause is listed
  at once.

## Tests

`crates/adam-schedule/tests/pause.rs` (manual clock: slots missed while paused, the first slot after a resume, a
one-shot spent while paused, a restart, idempotence, ownership) and `crates/adam-a2a-runtime/tests/schedules.rs`
(answers, `paused` in a record, `invalid params`).
