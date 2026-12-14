# adam-schedule

The schedules of an adam-rs agent folder ([ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)):
when each one is due, and the ids and conversations of the runs it fires. `adam-agent-fs` reads and checks
`schedules/<name>.md`; this crate evaluates them, without a clock or a store (every function takes the instants it
needs), and runs them: the `adam.schedule` agent, and `reconcile`, which reads the store and the runtime's clock.

**Built so far:** the promotion pass's schedule (ADR 0096 slice P2, [below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md#the-promotion-pass-as-a-scheduled-run)); slice 3, the evaluation; slice 4, the scheduler agent and `reconcile`; slice 5, `reconcile_store`,
and slice 6, `reconcile_until_stopped`, the worker component with which `adam-agent` and the coder run a folder's
schedules; `adam-engine` calls `reconcile` once at `start`, before its worker. After a dev reload, a host reconciles
with `adam_assembly::LiveAssembly::schedules()`.

## API at a glance

| Item | What |
|---|---|
| `ScheduleSpec::from_schedule(&Schedule)` | a schedule, with its `timezone` looked up in the time-zone database jiff bundles, never the host's (`tzdb-bundle-always`). `ScheduleError` (`agent`, `name`, `why`) for what the loader would have refused: none or more than one of `cron`, `at` and `after`, a value that does not parse, an unknown zone |
| `agent()`, `name()`, `when()`, `timezone()`, `prompt()`, `is_one_shot()` | what the file says; `When`, `Cron` and `At` are `adam-agent-fs`'s, re-exported |
| `hash()` | `sha256:<hex>` over agent, name, `cron`, `at`, `after`, `timezone` and prompt: any change to the file is a new spec, and a new scheduler (decision 5). The path is not in it |
| `due_after(after, anchor)` | the first due time strictly after `after`, or `None`. `anchor` is what an `after` counts from (the scheduler's anchor, decision 4); the other forms ignore it. A `cron` is searched up to eight years ahead (`0 0 29 2 *` across 2100) |
| `latest_due(since, now, anchor)` → `Option<Due { at, missed }>` | the latest due time in `(since, now]` and the count of those before it, which do not fire (decision 3); `missed` stops at `MISSED_MAX` (10 000), which means at least that many, and the latest is then found by searching back from `now`. A walk stops if a due time ever fails to move forward |
| `schedule_conversation_id(agent, name)` | `adam.schedule:<agent>/<name>`: the conversation of the scheduler run, one open per schedule (decision 1). The name is escaped (`%`, `/`, `@` as `%25`, `%2F`, `%40`; `team/weekly` is `team%2Fweekly`), so no name can make it another schedule's firing (`x@<due>`) or a session's (`s/<id>`) |
| `fired_conversation_id(agent, name, due)` | `adam.schedule:<agent>/<name>@<due>`, the name escaped the same way, the due time in UTC RFC 3339 as jiff writes it |
| `fired_run_id(agent, name, due)` | the id of the run a due time fires: a UUID v8 of SHA-256 over the tag `adam-schedule/fired-run/v1` and the length-prefixed agent, name and due time, the same on every replica and for every scheduler of the schedule (decision 2). Pinned by a test: changing it would fire every due time again after an upgrade |
| `trigger_of(conversation)` → `Option<Trigger { agent, name, due }>` | the trigger of a fired run, read back from its conversation (the name unescaped); `None` for a scheduler's conversation, another spelling of the due time or of the name's escapes, or any other conversation |

## The scheduler

| Item | What |
|---|---|
| `SchedulerAgent::new(agent)`, `scheduler_agent_name(agent)` | the scheduler of one agent's schedules, registered as `<agent>/adam.schedule` (`SCHEDULER_SUFFIX`), as a session round is `<root>/<subagent>`: a worker claims the runs of the agents it registered, so agents that share one database each step only their own schedulers. A schedule as a parked run (decision 1). Each step reads the time from the journal (`Ctx::now_journaled`), fires the latest due time since the last one (`latest_due`) in one journaled step, `fire`, through `Ctx::run_starter`, and parks until the next due time; a one-shot that fired ends `Done` (output `{"fired": [...]}`). A one-shot that has not fired is due whenever its time is, so an `at` that had already passed when its scheduler started fires late, once (decision 3). A message that wakes it early is read and dropped, and it parks again. **It never fails for a firing:** a start that fails with a retryable error (the store unavailable) parks it for `FIRE_RETRY` (30 s) without consuming the due time, and a fresh transition reads the clock again (so a later due time may replace it, counted in `missed`); a refused start (an agent this runtime does not know, a first message it refuses) is recorded as a `Firing` with its `error`, and the schedule goes on to the next due time. Only a schedule that no longer evaluates, or one of another agent, fails it; `reconcile` then refuses it too |
| `SchedulerState` | `schedule` (a `ScheduleRecord`: the file's fields, so a restart evaluates what was started), `hash`, `anchor` (the reconciling runtime's clock when it started, what an `after` counts from), `last_due`, and `fired`, the last `FIRINGS_KEPT` (20) `Firing { due, run, missed, created, error }` |
| A firing | a run of the root agent under `fired_run_id`, in `fired_conversation_id`, started with kind `message` (`FIRING_KIND`) and the payload `{"text": <prompt>, "schedule": {"name", "due", "missed"}, "context": {"adam.unattended": true}}` (nobody answers it, nor its children, which inherit the key), which an `LlmAgent` reads as a person's message. `created` is false when the run existed (another scheduler, or a replay, fired the due time first) or the start was refused (`error`) |
| `reconcile(runtime, agent, schedules)` → `Reconciled { started, kept, cancelled }` | decision 5; the runtime must have `SchedulerAgent::new(agent)` registered. For each `adam.schedule:<agent>/` conversation, the scheduler run that decides is its open one (at most one), else the one created last. Open with the same hash, or `Done` with it (a fired one-shot, or a `cron` that has no due time in the next eight years): kept; a `Done` run whose state carries no readable hash is kept too, so a fired one-shot never fires twice (only the `hash` field is read). Open with another hash: cancelled (`CHANGED_REASON`, `schedule changed`), the cancel committed, then started. None, failed (a cancel ends a run `Failed`), or finished with another hash: started with a new id and an anchor from the runtime's clock. An open scheduler no schedule asks for is cancelled (`REMOVED_REASON`). A start refused with `ConversationBusy` (another process started one first) reads the conversation again and decides again, up to three times; a schedule can then be named in both `cancelled` and `kept`. A schedule that does not evaluate is `ReconcileError::Schedule`, before anything changes. Schedules of another agent are ignored |
| `reconcile_store(store, agent, schedules)` | `reconcile` on a runtime of its own over `store`, with only `agent`'s scheduler registered: what a binary's worker component calls at start (`adam-agent`'s `schedules` component). That runtime has no notifier and the system clock: what it starts and cancels reaches the workers at their next poll, and a new scheduler's anchor is this process's time. `ReconcileError` is `Classify`: a schedule that does not evaluate is `Invalid`, the runtime's errors keep their class, so a caller retries what is retryable |
| `reconcile_until_stopped(store, agent, schedules, stop)` | a binary's `schedules` worker component: `reconcile_store` once at start, a retryable failure (the store not reachable yet) tried again with a backoff of up to a minute, then wait for `stop`; a stop ends it at once, a failure no retry mends is its error (which stops the process). Logs `schedules reconciled` |

## Schedules a caller made (`schedules/v1`)

| Item | What |
|---|---|
| `OwnedSchedules::new(runtime, agent, OwnedLimits)` | `create(subject, person, &NewSchedule)`, `list(subject, person)`, `delete(subject, person, id)` (`person`: the verified facts, or the pseudonym) over a runtime with `SchedulerAgent::new(agent)` registered. A schedule is a scheduler run in `adam.schedule:~<subject>/<id>` (`owned_schedule_conversation_id`), a conversation no `reconcile` lists or cancels; the `id` is its run id. No `Store` method: the runs are the store. `OwnedError` is `Classify` (`Invalid`, `Rejected` at the cap, `NotFound` for another caller's id) |
| `validate(agent, id, &NewSchedule, &OwnedLimits, now)` | exactly one of `cron`, `at`, `after`; the zone known; `at` after `now`; a `cron` whose next 64 gaps are all at least `min_interval`; an `after` at least that long; a prompt not empty, no NUL, within `max_prompt_bytes` |
| `Owner { subject, id, person? }` in `SchedulerState` | when set, each firing starts in `owned_firing_conversation_id` = `<subject>:schedule/<id>@<due>` through `RunStarter::start_owned_firing`: a task of that caller (`adam-a2a-runtime` reads `<subject>:<context>` as ownership). `person` (`{"sub", "links"?}`) is what the agent verified when the schedule was made: each firing adds it to the context as `PERSON_CONTEXT_KEY` (`vymalo.verifiedPerson`), with no assertion at fire time; `list` and `delete` leave out a schedule made for another person. A folder schedule has none and fires unowned as before |

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md):

- [The promotion pass as a scheduled run](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md#the-promotion-pass-as-a-scheduled-run)
- [Time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md#time)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md#tests)
