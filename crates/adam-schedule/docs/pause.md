# Schedules: pause and resume

Messages to the scheduler run: `PAUSE_KIND` `adam.schedule.pause` and `RESUME_KIND` `adam.schedule.resume`, payload
`{"at": <time of the call>}`. `SchedulerState::apply` folds them into `paused` and `resumed_at` at its next step.
`list` folds the inbox first (`adam_runtime::pending_inbox_of`), so a pause is listed at once.

- A paused scheduler fires nothing and counts no slot as missed. It parks with no timer. A one-shot (`at`, `after`)
  parks until its time, then ends `Done` with no firing (spent).
- A resume arms the first slot after `resumed_at`. A slot that fell while paused never fires.
- Both are idempotent, and the state is the run's, so a pause survives a restart.
