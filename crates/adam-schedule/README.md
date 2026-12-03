# adam-schedule

The schedules of an adam-rs agent folder ([ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)):
when each one is due, and the ids and conversations of the runs it fires. `adam-agent-fs` reads and checks
`schedules/<name>.md`; this crate evaluates them, without a clock or a store (every function takes the instants it
needs), and runs them: the `adam.schedule` agent, and `reconcile`, which reads the store and the runtime's clock.

**Built so far:** the promotion pass's schedule (ADR 0096 slice P2, [below](#the-promotion-pass-as-a-scheduled-run)); slice 3, the evaluation; slice 4, the scheduler agent and `reconcile`; slice 5, `reconcile_store`,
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

## The promotion pass as a scheduled run

The promotion pass ([ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md),
slice P2) is a scheduled run in the sense of ADR 0060: a parked run that wakes at each due time of a cron. It is
`SchedulerAgent`'s sibling, and it runs the pass itself in a journaled step instead of starting another agent.

| Item | What |
|---|---|
| `PromotionAgent::new(agent, pass)`, `.policy(..)`, `.timeout(..)` | the run of one agent's pass, registered as `<agent>/adam.promotion` (`promotion_agent_name`), given the `DynPromotionPass` the process built. Each step reads the time from the journal, runs the pass at the latest due time since the last (`ScheduleSpec::latest_due`: a downtime runs one pass and counts what it missed) under `timeout` (default 10 minutes), records the outcome and parks until the next due time. A message that wakes it early is read and dropped. **It never fails for a pass:** a failed or timed-out pass is recorded with its error and `retryable`, and the next due time tries again |
| `PromotionState` | `cron` (UTC), `audience`, `hash` (of both), `anchor`, `last_due`, **`watermark`** and the last `PASSES_KEPT` (10) `PassRecord { due, at, ok, evidence_submitted, promoted, rejected, deferred, error, retryable, missed }`. The watermark is the previous pass's `next_watermark`, kept **only when the pass answered `Ok`** and never moved back; it is the one place it lives (ADR 0096 decision 9). A record is data for the log, never the truth: L2 is |
| `reconcile_promotion(runtime, agent, cron, audience)` → `PromotionReconciled::{Kept, Started}` | one open run per conversation `adam.promotion:<agent>` (`promotion_conversation_id`). An open run with the same cron and audience is kept; one with another is cancelled (`PROMOTION_CHANGED_REASON`) and a new run started with **no watermark** (its first pass resubmits all of L1: an upsert, so it costs time and not correctness); none open starts one. A start refused with `ConversationBusy` (another process won) reads again, up to three times. A cron that does not evaluate is `ReconcileError::Schedule` (`Invalid`) and changes nothing. The runtime must have `PromotionAgent` registered |
| `promotion_until_stopped(store, agent, pass, cron, audience, stop)` | a binary's `promotion` worker component: `reconcile_promotion` on a runtime of its own over `store`, a retryable failure tried again with a backoff of up to a minute, then wait for `stop`. The runtime that steps the run registers `PromotionAgent` too |
| `parse_promotion(get, l2, l1, &mut problems)` → `Option<PromotionSettings>` | the `MEMORY_PROMOTION*` variables (`MEMORY_PROMOTION_ENV` and its siblings), read by `adam-agent` and `adam-coder` the way every variable is: nothing fails here, a problem is a line the binary turns into exit 78. `None` is `off`, the default, and then nothing else is read. `builtin` and `a2a` need an L2 (`l2`) and an L1 folder (`l1`); `a2a` needs a URL (`https`, or `http` on loopback, no credentials) and a token. The cron is checked with the parser of ADR 0060, the timeout with the `after` grammar (`30s`, `10m`, `1h30m`) |
| `PromotionSettings`, `PromotionMode` | `mode` (`Builtin`, or `A2a { url, token }` with the token a `SecretString`), `schedule` (default `DEFAULT_SCHEDULE`, `0 */6 * * *`), `timeout` (default `DEFAULT_TIMEOUT`, 10 minutes). `Debug` shows neither the URL nor the token. `label_key()` is the key `adam_memory::l1_label` hashes the L1 scope under: `MEMORY_PROMOTION_LABEL_KEY`, else a one-way derivation from the token, else a fixed tag. `unbuilt()` is the text a binary refuses with while no adapter is built |

**Where the pass runs.** The L1 half runs in each process that holds an L1 folder; the judge half is idempotent, so two
processes sharing a run store cost a second review and never a second lesson, and they share one open run. Under
`ClaimScope::Pinned` (the coder) the run belongs to the first worker that claimed it, with the gap ADR 0060 names.

**What is not built (slice P2 stops here).** No binary registers `PromotionAgent` yet: the built-in pass needs a durable
`Evidence` adapter (the stores implement `Memory` only) and a `Reviewer`, and the delegate is slice P3. A binary that is
given a valid `MEMORY_PROMOTION` exits 78 with `PromotionSettings::unbuilt`. The first adapter adds two lines to each binary:
`.agent(PromotionAgent::new(..))` beside the scheduler and a `promotion` worker component calling
`promotion_until_stopped`.

## Time

A `cron` whose minute and hour fields are both restricted (neither starts with `*` or `?`) names **times of day**,
evaluated on civil time in the zone. An interval's skips (to the next hour, to the next day) stop at the zone's next transition and never go back, so a 45-minute change (Pacific/Chatham) or a fall-back across midnight loses no minute and repeats none. A time that a DST change skips fires where jiff's `compatible` puts it: in
`Europe/Berlin`, 02:30 on the day clocks go forward is 03:30. A time that it repeats fires once, at the earlier
offset. Any other `cron` is an **interval**, matched on every minute of the instant line: `*/15 2 * * *` fires eight
times on the day clocks go back and not at all on the day they go forward, as Vixie cron does. An `at` in civil time
follows the times-of-day rule; an `at` with an offset and an `after` are instants.

## Tests

`cargo test -p adam-schedule`:

* `tests/due.rs` covers DST in `Europe/Berlin` (a skipped and a repeated time of day, an interval through both), UTC
  and a half-hour zone, the day rule, a date eight years ahead, the one-shots and their anchor, missed due times and
  the cap, the refusals, and what the hash covers.
* `tests/scheduler.rs`, on the memory store with a `ManualClock` and a real worker: an `after` that fires once,
  records its trigger and ends, and is kept (not fired again) a day later; a five-hour outage that fires one with
  `missed: 4` on a new process; two processes that start one scheduler and fire each of three hours once (the
  scheduler's own state agrees); removed, changed and changed back (three runs, one open, the reasons); removed and
  added back unchanged; a past `at` that fires late, once; a refused firing recorded while the schedule goes on; a
  firing the store fails, tried again after `FIRE_RETRY` and fired once (`FaultyStore`); a bad schedule that changes
  nothing and another agent's scheduler left open; a message that wakes a scheduler, is read, and fires nothing.
* `tests/scheduler.rs` also: `reconcile_store` starting schedulers another runtime steps (and, given none, keeping a
  fired one-shot); two agents on one store, each process stepping its own schedulers and every firing reaching its own
  agent.
* Unit tests in `src/reconcile.rs`: a start refused as busy over a stale listing reads again and keeps the other
  process's scheduler; the open run decides over a finished one that looks newer.
* `tests/promotion.rs`, the same way with a scripted pass: a pass at each due time and not before, its first input with
  no watermark and the next with the one in the run's state; a failed pass that moves nothing and is tried again from
  the held watermark; a pass that hangs, abandoned at its timeout; a day's downtime that runs one pass and counts what
  it missed; two processes on one store with one open run and one pass per due time; a changed cron that restarts the
  run with no watermark; a bad cron refused before anything changes; the component that starts the run and waits for
  the stop. Unit tests in `src/promotion_settings.rs`: off by default and reading nothing else, an unknown mode, no L2 or
  L1, `a2a` without a URL or token, the URL's scheme and host, no secret in a problem or in `Debug`, the label key.
* Unit tests in `src/ids.rs` cover the conversations, the trigger read back, and the fired id (stable, distinct,
  pinned).
