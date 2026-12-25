# adam-memory-a2a

The delegating promotion pass of adam-rs: `A2aPass` is a [`PromotionPass`](../adam-memory/README.md) whose judge is another agent that speaks A2A (ADR 0096, slice P3). It lives here so the memory port names no A2A or HTTP type.

![the four steps of a pass](docs/pass.svg)

The request carries the pass id, thresholds, and per candidate its promotion id, audience, scrubbed root cause and remedy, counts, score and opaque `l1:` labels. It holds **no L1 key, run, conversation or caller id, message, tool output, repository, path, host or token**. Tests read it off the wire.

The task is one user message with one `DataPart` (`application/vnd.adam.promotion+json`, `adam.promotion.request/v1`), id `promo:<pass id>`. The extension `https://agents.vymalo.com/a2a/extensions/promotion/v1` is in `A2A-Extensions` and the message. Polling runs from 500 ms up to 10 s. The answer is one artifact with one `DataPart` (`adam.promotion.verdicts/v1`, `deny_unknown_fields`).

## Use

```rust,ignore
let delegate = Delegate::new("https://judge.example.com", SecretString::from(token))?
    .timeout(Duration::from_secs(600));
let pass = A2aPass::new(local, memory.clone(), lesson_settings, delegate).scope_label("my-scope");
```

`local` is a `PassLocal`. `lesson_settings` is what `memory` was built with. The binaries use `build_pass(settings, PassParts)` (`adam_service::with_promotion`). `PassParts::evidence` is the store `MEMORY_URL` names. `None` keeps evidence in the process, lost on restart. `PassParts::over` says whose memory the pass works through: the one configured scope, or every verified holder's, each by itself. There the pass id is made from a keyed label, never from the person, and a holder's chats must agree in place of two L1 scopes, so the request says `min_l1_scopes` 1.

[Failures](docs/fail-closed.md), [the delegate](docs/delegate.md), [the sample delegate and tests](docs/sample-delegate.md).
