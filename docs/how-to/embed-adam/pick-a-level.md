# Embed adam: pick a level

Part of [embed adam](../embed-adam.md).

| You want | Depend on | Entry point |
|---|---|---|
| a folder's agent in your process | `adam-agent` (a library too, `publish = false`), `adam-service` | `adam_agent::agents(def, card, workers)`, then `adam_service::serve(&ServiceConfig, agents, shutdown)` ([README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/bin/adam-agent/README.md#library)) |
| your own agent with Rust tools | the `adam` facade | `use adam::prelude::*`: `#[tool]`, `tools!`, `LlmAgent`, `adam::include_agent!()`. Features `macros` and `remote` (default), `a2a`, `mcp`, `dev` ([README](../../../crates/adam/README.md)) |
| only the process plumbing | `adam-host` | `Role` and `Host`: `.control_plane(name, f)`, `.worker(name, f)`; `Host::run(shutdown)` stops the control plane before the workers ([README](../../../crates/adam-host/README.md)) |
| no server, nothing on the network | `adam-engine` | [embed in an application](../embed-in-an-app.md). Turn off `adam-a2a`'s `server`, `adam-a2a-runtime`'s `push`, `adam-assembly`'s `remote` (`adam`'s too) and `adam-ui`'s `thread-tools` on every dependency, or Cargo turns them back on ([README](../../../crates/adam-engine/README.md)) |
| a different database | implement `Store` | [store adapters](../../reference/store-adapters.md) |
