# notify-postgres: guarantees

- **At most once, in order per publisher, best effort.** A notification can be lost (nobody listening, a reconnect, a
  full queue, an oversize event). None is duplicated by this crate. Nothing in the runtime depends on one arriving.
  PostgreSQL folds identical channel-and-payload pairs of one transaction into one, so a batch with the same payload
  twice delivers it once. A duplicate is indistinguishable, so nothing counts them.
- **Events do not echo and are not re-published.**
- **Events are not replayable.** After a gap the durable record (`Runtime::view`) is the truth, and the SSE
  subscription polls it. The only memory is each process's `BroadcastSink`: the last 30 seconds, at most 64 events per
  run, for a late subscriber. Events delivered into `local` are recorded there from the moment the process hears
  them. A gap in the connection is still a gap.
- **The listener holds one connection of its own while `run` runs**, outside the pool, so the store's capacity does
  not shrink. `LISTEN` is per session: connect directly or through a session-mode pooler. A transaction-mode pooler
  (PgBouncer's default) silently breaks it.
- **Signals only trigger a re-read.** The version compare-and-swap decides every race, so a spurious or late signal
  costs one poll.
