# The core blocks

The crates a run passes through, from the contracts at the bottom to the process at the top. [The crate map](05-building-block-view.md#the-crate-map) draws the dependencies. 

| Crate | What it is |
|---|---|
| `adam-error` | `ErrorClass`, `Classify`. No I/O. |
| `adam-cell` | `Cell`, `Lazy`, `get_or_init`: state changed with no `await`, no `std` lock ([synchronization](crosscutting/02-synchronization.md)). |
| `adam-core` | The `Store` port and the run types: record, journal, lease, update. |
| `adam-model` | The `ModelClient` and `ModelCredentials` ports, request and response types. |
| `adam-runtime` | The run state machine: `Agent`, journal, workers, retry, `Notifier`, `EventSink`, child runs. |
| `adam-llm-agent` | `LlmAgent`: a durable model-and-tool loop that implements `Agent`. |
| `adam-a2a` | The `TaskBackend` port and the A2A 1.0 server over it. |
| `adam-a2a-runtime` | `RuntimeTaskBackend`: the A2A backend over the runtime. |
| `adam-assembly` | Binds an agent folder to agents: tool groups, subagents, hooks. |
| `adam-host` | `Role`, `Placement` and the supervisor that runs components and stops them in order. |
| `adam-service` | `serve(ServiceConfig, Agents, shutdown)`: the shared composition of every agent binary. |

Inside the runtime and the loop: [the components](building-blocks/01-runtime-and-loop.md).

## Binaries

| Binary | What it is |
|---|---|
| `adam-agent` | The one agent binary: profiles `chat` and `coder`. |
| `adam-egress` | HTTPS-only egress proxy for run pods, in the same image. Run pods may reach nothing else (ADR 0042). |
