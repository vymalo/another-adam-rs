# The crates it is built from (3)

| [`adam-runtime`](../../adam-runtime/README.md), [`adam-llm-agent`](../../adam-llm-agent/README.md), [`adam-core`](../../adam-core/README.md), [`adam-agent-fs`](../../adam-agent-fs/README.md), [`adam-model`](../../adam-model/README.md), [`adam-error`](../../adam-error/README.md), [`adam-budget`](../../adam-budget/README.md), [`adam-device-state`](../../adam-device-state/README.md), [`adam-code-tools`](../../adam-code-tools/README.md), [`adam-schedule`](../../adam-schedule/README.md), [`adam-macros`](../../adam-macros/README.md) (`#[tool]`, only the proc-macro crate: `proc-macro2`, `quote`, `syn`) | nothing: they have no server parts |

It also depends on `a2a-lf` (the A2A types, data only: ADR 0047's confirmed decision 1), `tokio` (`rt`, `sync`,
`time`), `futures` (the `Stream` of a run's events), `async-trait` (the engine's event sink), `serde_json` (what a
withheld file says), `thiserror`, `uuid` and `tracing` (a firing whose state cannot be read is left out of
`firings` with a warning, as `list` leaves out a task). `adam-llm-agent` is taken with the feature `schema`
(`schemars` for `#[tool]`'s `JsonSchema` derive), which is otherwise opt-in.
