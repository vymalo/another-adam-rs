# Tests

- **No run context.** A hook gets no `Ctx`, no store and no secret. A deciding request's key is
  `<plugin>/<point>/<id>`: the loop's journal key is not part of a compiled hook's inputs today, and
  a replay sends no request at all. An observer's key is the event's own, stable across replays.
- **The set's deadline is separate.** `HookLimits` defaults to 1 s per plugin call and is measured
  after it returns, so a host that wants the protocol's 2 s builds its set with
  `HookSet::with_limits`.
- **Actions are not built.** A reply that asks for one is refused with `Unsupported` rather than
  silently dropped (ADR 0050, slice H1d).

## Tests
