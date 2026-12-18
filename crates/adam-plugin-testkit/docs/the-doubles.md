# The doubles

| Double | What it does |
|---|---|
| `Allows` | continues, counting the `before_tool` and `after_tool` calls |
| `Answers(Decision)` | answers that decision, again and again |
| `Fails::new(class, times)` / `Fails::always(class)` | fails with that class that many times, then continues |
| `Panics` | panics on purpose in `before_tool` |
| `Rewrites` | sets `arguments["rewritten"] = true` |
| `Sleeps(Duration)` | blocks, to miss a deadline |
| `Records::new(Subscriptions)` | an observer that records every event it is offered, with the subscriptions it is given (ADR 0050, slice H5): `events()` and `names()` |

## `plugin_conformance!`
