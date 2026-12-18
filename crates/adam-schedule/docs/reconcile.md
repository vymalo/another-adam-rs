# Schedules: `reconcile`

`reconcile(runtime, agent, schedules)` returns `Reconciled { started, kept, cancelled }` (decision 5). The runtime needs
`SchedulerAgent::new(agent)`. Per `adam.schedule:<agent>/` conversation, the open run decides, else the last created.

| That run | Outcome |
|---|---|
| open, same hash | kept |
| `Done`, same hash (a fired one-shot, or a `cron` with no due time in eight years) | kept. A `Done` with no readable hash is kept too, so a fired one-shot never fires twice |
| open, another hash | cancelled (`CHANGED_REASON`), committed, then started |
| none, `Failed` (a cancel ends `Failed`), or finished with another hash | started with a new id and an anchor from the runtime's clock |
| open, no schedule asks for it | cancelled (`REMOVED_REASON`) |

- `ConversationBusy` on start (another process was first) re-reads, up to three times. A schedule can then be in both
  `cancelled` and `kept`.
- An unevaluable schedule is `ReconcileError::Schedule`, before anything changes. Other agents' schedules are ignored.

## Store and worker forms

`reconcile_store(store, agent, schedules)` runs `reconcile` on a runtime of its own over `store`, with only `agent`'s
scheduler registered. It has no notifier and uses the system clock, so starts and cancels reach workers at their next
poll.

`reconcile_until_stopped(store, agent, schedules, stop)` is a binary's `schedules` worker component: reconcile at start,
retry a retryable failure with backoff up to a minute, then wait for `stop`. Another failure stops the process.
