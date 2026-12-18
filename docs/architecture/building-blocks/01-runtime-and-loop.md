# Inside the runtime and the agent loop

`adam-runtime` claims and commits runs. `adam-llm-agent` is the turn loop it steps.

![Components of adam-runtime and adam-llm-agent. The worker claims a run from the store and steps the turn loop, which calls the model and the tools. The runtime journals, signs and commits.](../img/runtime-loop.svg)

| Component | What it does |
|---|---|
| Worker | Claims due runs, advances each one transition, commits with a CAS on `version`, renews the lease ([worker](../runtime/03-the-run-lifecycle.md)). |
| Journal | `Ctx::step` records each outcome; a replay runs no effect twice. |
| Seal | Signs the document committed as a run's state; checks it on decode. |
| Retry | A `Transient` error backs off exponentially; `retry_after` makes the wait the larger ([errors](../crosscutting/03-errors.md)). |
| Child runs, sessions | A child tells its parent when it ends. A session is a conversation of child runs of one agent. |
| Turn loop | One model call, then the tool calls it asked for, each a journaled step. |
| Tools | A `Tool`, or a `ToolSource` for tools unknown at build time. A turn's calls run at once, up to a limit. |
| History | Fitted to the model's budget. A long tool result is kept whole and paged. |
| Compaction | A history near the budget is summarised once, at a journaled step. |
| Images | A model that sees gets the picture; one that cannot gets a line of text. |
| Turn signing | Each assistant and tool turn is signed at commit. |
| Model switch, jobs | A run continues at another model, gateway or wire, or parks on a provider job or refusal. |
