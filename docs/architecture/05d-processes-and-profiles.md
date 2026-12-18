# Processes, roles and profiles

`adam-service`'s `serve(ServiceConfig, Agents, shutdown)` is the whole process. A binary builds its agent and hands over `Agents { name, card, register, options }`. `serve` picks the store from `DATABASE_URL`, connects it, builds the runtime, the A2A router and the signals, and registers the role's components with an `adam_host::Host`.

![serve() composes the store, the runtime and the components, which the Host supervises. A control-plane process gets starters only.](img/processes.svg)

## The three roles

| `ROLE` | Components | Needs |
|---|---|---|
| `all` (default) | `a2a-server`, `worker`, `notify` | every variable |
| `control-plane` | `a2a-server`, `notify`, over starters only: it starts, delivers, cancels and views runs, never steps | `DATABASE_URL`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`; no model, GitHub or workspace |
| `worker` | `worker`, `notify`, `health` (`GET /healthz` on `LISTEN_ADDR`) | all but `A2A_BEARER_TOKENS` and `PUBLIC_URL` |

* Roles meet in the store (the record, its CAS, the leases) and in [`NOTIFY`](runtime/06-signals-and-events.md).
* On SIGTERM `Host` stops the control plane first (open streams get 10 s), then the workers, unbounded, so they commit their steps. A component that stops alone stops the rest in that order; the process exits 70 naming it.
* Several `adam-agent` processes with different folders can share a database: runs are scoped by agent name.

[The two profiles](building-blocks/05-the-two-profiles.md).
