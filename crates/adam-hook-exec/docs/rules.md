# adam-hook-exec: the rules

- **Fail closed.** A missed deadline, a non-JSON line, an unreadable reply or a dead child is an error, never a `Continue`.
- **Killed and restarted.** A program that closes its output or writes what it must not is killed at once. Three deadlines in a row kill it too. Its deciding points are `Transient` until the backoff (1 s, doubling to 30 s) ends, then it restarts. One kill advances the backoff once.
- **No I/O under the lock.** A writer thread owns stdin through a bounded queue, a reader thread owns stdout. A program that stops reading is broken, never waited for. No `std` channel (ADR 0101): `adam_cell::Cell` and `park_timeout`.
- **Only what it should see.** Each payload is scrubbed whole. A rewrite applies only when the scrubbed payload equals the real one. Otherwise it is `Invalid` and denied, so a program cannot write a redaction marker into a real call. The reason is scrubbed too. The child gets an empty environment, then `SAFE_VARS`, then the configured variables. Its stderr is logged scrubbed.
- **No run context.** A hook gets no `Ctx`, store or secret. A deciding request's key is `<plugin>/<point>/<id>`. An observer's key is the event's own, stable across replays.
- **The set's deadline is separate.** `HookLimits` defaults to 1 s per plugin call, measured after it returns. For the protocol's 2 s, build the set with `HookSet::with_limits`.
- **Actions are not built.** A reply asking for one is refused as `Unsupported`, not dropped (ADR 0050, slice H1d).
