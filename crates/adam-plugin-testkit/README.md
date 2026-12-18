# adam-plugin-testkit

The doubles and conformance cases of [`adam-plugin`](../adam-plugin/README.md) (ADR 0050, slice H1). Test code, not a
product.

| Double | What it does |
|---|---|
| `Allows` | continues, counting `before_tool` and `after_tool` calls |
| `Answers(Decision)` | answers that decision, always |
| `Fails::new(class, times)`, `Fails::always(class)` | fails with that class that many times, then continues |
| `Panics` | panics in `before_tool` |
| `Rewrites` | sets `arguments["rewritten"] = true` |
| `Sleeps(Duration)` | blocks, to miss a deadline |
| `Records::new(Subscriptions)` | records every event it is offered (H5): `events()`, `names()` |

## Conformance macros

Invoke both at **module level** in a crate's `tests/`. A test declared inside a function is not collected.

- `plugin_conformance!(|| HookSet::new().with_limits(HookLimits { .. }))` defines the cases a hook set must pass,
  including the deadline case, asserted against the limits the set chose. `an_ask_lets_the_plugins_after_it_refuse`
  (H8): a `before_tool` `Ask` does not end the set, a later `Deny` wins, and of two asks the first stands.
- `events_conformance!(|| HookSet::new() ...)` (H5) defines three more: declared events are valid and agree, every
  subscription can match something, and an observer is offered a custom event only when it subscribes to it. A probe
  on `probe.*` sees `probe.hit`, not `elsewhere.miss` or a core event. One on the default sees the core event and no
  custom one. It uses `Records`.
