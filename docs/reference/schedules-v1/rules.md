# `schedules/v1`: pause and resume rules

- **Pause** stops firing and keeps the schedule. A slot that falls while paused never fires and is not counted missed. A run
  already fired goes on.
- **Resume** arms the first slot **after the call**. A one-time schedule (`at`, `after`) whose time passed while paused is
  spent without firing: unlisted, and its id answers `invalid params`.
- Both are idempotent: same data, no change.
- An id that does not exist, is spent, or is another caller's (or person's, with the person gate on) is `invalid params`.
- `create` and `list` records carry `"paused": true` while paused (absent otherwise), and no `next`.
- The pause is in the schedule's stored run, so it survives a restart. `pause` and `resume` are messages to the scheduler run
  (`adam.schedule.pause`, `adam.schedule.resume`, payload `{"at": <time of the call>}`) applied on its next step. `list` reads
  unapplied messages, so a pause lists at once. The store gains no method.

Tests: `crates/adam-schedule/tests/pause.rs` (manual clock, slots missed, first slot after resume, one-shot spent, restart,
idempotence, ownership) and `crates/adam-a2a-runtime/tests/schedules.rs` (answers, `paused`, `invalid params`).
