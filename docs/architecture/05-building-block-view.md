# Building block view

The building blocks of adam-rs are its crates. This page maps them and links to the page for each group. The workspace is `crates/*` and `bin/*` (root `Cargo.toml`); a new crate joins by adding a directory with a `README.md`.

## The crate map

An arrow means "depends on". A solid arrow is a `[dependencies]` entry. A dotted arrow is an optional dependency behind a Cargo feature. The service enables its three stores by default (`default = ["store-postgres", "store-sqlite", "store-mongodb"]`), so the binaries link all of them.

This is the container view of the core chain, one crate per box. Nearly every crate also depends on `adam-error`, and most depend on `adam-cell`; the picture leaves both out. Section [the core](05a-core.md) draws the components inside `adam-runtime` and `adam-llm-agent`.

```mermaid
---
title: "C4 container view: the core chain of adam-rs, as crates"
accTitle: Core chain of adam-rs, as crates
accDescr: The crates from adam-core up to the binaries. An arrow means depends on. The three stores are optional features of adam-service.
---
flowchart BT
    core["adam-core<br/>[crate]<br/>Store port, run types"]
    model["adam-model<br/>[crate]<br/>ModelClient port"]
    plugin["adam-plugin<br/>[crate]<br/>hook vocabulary"]
    budget["adam-budget<br/>[crate]<br/>budget, Admission port"]
    memory["adam-memory<br/>[crate]<br/>L1 and L2 memory ports"]
    rt["adam-runtime<br/>[crate]<br/>run state machine, worker"]
    llm["adam-llm-agent<br/>[crate]<br/>model and tool loop"]
    a2a["adam-a2a<br/>[crate]<br/>TaskBackend port, A2A server"]
    a2art["adam-a2a-runtime<br/>[crate]<br/>A2A backend over the runtime"]
    fs["adam-agent-fs<br/>[crate]<br/>agent-folder parser"]
    asm["adam-assembly<br/>[crate]<br/>binds a folder to agents"]
    facade["adam<br/>[crate]<br/>facade"]
    host["adam-host<br/>[crate]<br/>roles and supervisor"]
    service["adam-service<br/>[crate]<br/>serve(): the shared composition"]
    stores["adam-store-postgres, -mongodb, -sqlite<br/>[crates]<br/>Store adapters"]
    coder["adam-coder<br/>[crate]<br/>the coder profile"]
    agent["adam-agent<br/>[binary]<br/>chat and coder profiles"]

    model --> core
    rt --> core
    rt --> model
    rt --> plugin
    llm --> rt
    llm --> model
    llm --> plugin
    llm --> budget
    llm --> memory
    asm --> llm
    asm --> fs
    facade --> asm
    a2art --> rt
    a2art --> a2a
    a2art --> fs
    service --> a2art
    service --> host
    service --> budget
    service --> memory
    service --> plugin
    service -.->|optional feature| stores
    stores --> core
    coder --> service
    coder --> llm
    agent --> coder
    agent --> service
    agent --> facade
```

The picture is a selection. Every diagram on these pages leaves out the test kits: `adam-store-testkit`, `adam-notify-testkit`, `adam-model-testkit`, `adam-mcp-testkit`, `adam-code-tools-testkit`, `adam-export-testkit`, `adam-admission-testkit`, `adam-confine-testkit`, `adam-device-state-testkit`, `adam-memory-testkit`, `adam-plugin-testkit`, `adam-session-link-testkit` and the `adam-agent-fixture`. Each runs the conformance suite of its port ([testing](../how-to/testing.md#adding-a-backend)).

## The pages of the building block view

| Page | Blocks |
|---|---|
| [The core](05a-core.md) | `adam-error`, `adam-cell`, `adam-core`, `adam-model`, `adam-runtime`, `adam-llm-agent`, `adam-a2a`, `adam-a2a-runtime`, `adam-assembly`, `adam-service`, `adam-host`, the binaries. Two component diagrams |
| [Adapters](05b-adapters.md) | the stores, the notifier, the model wires, the workspace and its environments, MCP, ACP, the agent folder, the UI tools, the embedded engine, the facade |
| [Governance and support](05c-governance-and-support.md) | budget and admission, confinement, device state, configuration, telemetry, plugins and hooks, memory, session links, questions, schedules, export |
| [Processes, roles and profiles](05d-processes-and-profiles.md) | what `serve` builds, the three `ROLE`s, the two profiles of `adam-agent` |

Every crate has a `README.md` with its API, variables and tests ([repository layout](../reference/repository-layout.md)).
