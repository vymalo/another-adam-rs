# Schedules a caller made (`schedules/v1`)

`OwnedSchedules::new(runtime, agent, OwnedLimits)` offers `create(subject, person, &NewSchedule)`, `list`, `pause`,
`resume` and `delete`, each `(subject, person, id)`. `person` is the verified facts, or the pseudonym. The runtime
needs `SchedulerAgent::new(agent)` registered.

A schedule is a scheduler run in `adam.schedule:~<subject>/<id>` (`owned_schedule_conversation_id`), a conversation no
`reconcile` lists or cancels. The `id` is its run id. No `Store` method: the runs are the store.

`OwnedError` is `Classify`: `Invalid`, `Rejected` at the cap, `NotFound` for another caller's id.

`validate(agent, id, &NewSchedule, &OwnedLimits, now)` requires:

- exactly one of `cron`, `at`, `after`, and a known zone;
- `at` after `now`;
- a `cron` whose next 64 gaps are all at least `min_interval`; an `after` at least that long;
- a prompt that is not empty, has no NUL, and fits `max_prompt_bytes`.

[Pause and resume](pause.md) · [Ownership of a firing](ownership.md)
