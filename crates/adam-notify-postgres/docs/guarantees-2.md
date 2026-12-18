# Guarantees (2)

* **At most once, in order per publisher, best effort.** A notification may be
  lost (nobody listening, a reconnect, a full queue, an oversize event); none is
  duplicated by this crate. Nothing in the runtime depends on one arriving.
  PostgreSQL folds identical channel-and-payload pairs of one transaction into
  one, so a batch that carries the same payload twice delivers it once; whether
  the second copy is in that batch depends on timing, and a duplicate is
  indistinguishable from the first, so nothing counts them.
* **Events do not echo and are not re-published.**
* **Events are not replayable.** After a gap the durable record
  (`Runtime::view`) is the truth; that is what the SSE subscription polls. The only memory is the
  `BroadcastSink` of each process, which keeps the last 30 seconds (at most 64 events) of a run for a
  subscriber that attaches late; the events this crate delivers into `local` are recorded there like
  local ones, from the moment the process hears them, and a gap in the connection is still a gap.
* **The listener holds one connection of its own for as long as `run` runs**,
  outside the pool, so it does not shrink the store's capacity. `LISTEN` is per
  session, so connect directly or through a session-mode pooler; a
