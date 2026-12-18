# Schedules: the scheduler

`SchedulerAgent::new(agent)` is registered as `<agent>/adam.schedule` (`scheduler_agent_name`, `SCHEDULER_SUFFIX`). A
worker claims only the agents it registered, so agents sharing a database each step only their own schedulers. A
schedule is a parked run (decision 1).

Each step reads the time from the journal (`Ctx::now_journaled`), fires the latest due time since the last one in one
journaled step (`fire`, through `Ctx::run_starter`), and parks until the next. A one-shot that fired ends `Done`
(`{"fired": [...]}`). An `at` already past at start fires late, once (decision 3). A message that wakes it early is
dropped.

**It never fails for a firing.**

- A retryable start failure (store unavailable) parks it for `FIRE_RETRY` (30 s) without consuming the due time. A
  later due time may replace it, counted in `missed`.
- A refused start (unknown agent, a first message refused) is recorded as a `Firing` with its `error`, and the schedule
  goes on.
- Only a schedule that no longer evaluates, or one of another agent, fails it.

`SchedulerState`: `schedule` (a `ScheduleRecord`, so a restart evaluates what was started), `hash`, `anchor` (the
reconciling runtime's clock at start), `last_due`, `paused`, `resumed_at`, and the last `FIRINGS_KEPT` (20)
`Firing { due, run, missed, created, error }`.

[A firing](firing.md) · [`reconcile`](reconcile.md)
