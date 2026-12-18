# Admission: the budget, the pools and the permit

Work asks the process's `Admission` for a seat before it starts. A seat belongs to a [`Pool`](../../../crates/adam-budget/README.md) (ADR 0065). The pools: `ModelCalls` around a model call, `ToolCalls` around a tool call, and those for processes, git, MCP servers and command memory. **Dropping the `Permit` releases it**, so a cancelled, failed or panicking holder frees its share and nothing releases twice.

![Admission states: asked, then admitted, waiting, parked, needing a person, or refused.](img/admission.svg)

| Where | What it asks | A refusal does what |
|---|---|---|
| `gate::Admitted`, around the model client | one `ModelCalls` seat per `complete`/`stream`, until the answer or stream ends | a `RateLimited` failure with `retry_after`: the run waits, then parks (ADR 0061, 0067) |
| Tool loop (`LlmAgent::drive_one`) | one `ToolCalls` seat per call | waits up to a minute, then runs anyway with a warning: **a run never fails because a slot was busy** |
| `commands::run` | one `Processes` seat per command of this container, until the process is gone | waits up to a minute, then fails as retryable (`RateLimited`) |
