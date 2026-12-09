# The core blocks

The crates a run passes through, from the contracts at the bottom to the process at the top. [The crate map](05-building-block-view.md#the-crate-map) draws the dependencies.

## The chain

| Crate | What it is | Used by |
|---|---|---|
| [`adam-error`](../../crates/adam-error/README.md) | `ErrorClass` and the `Classify` trait. No I/O, no dependencies. | every crate |
| [`adam-cell`](../../crates/adam-cell/README.md) | `Cell`, `Lazy` and `get_or_init`: state changed by code with no `await`, with no `std` lock ([synchronization](08-crosscutting-concepts.md#synchronization)). | most crates |
| [`adam-core`](../../crates/adam-core/README.md) | The `Store` port and the run types: record, journal, lease, update. | the runtime, the stores, the export |
| [`adam-model`](../../crates/adam-model/README.md) | The `ModelClient` and `ModelCredentials` ports, and the request and response types. | the runtime, the agent loop, the wires |
| [`adam-runtime`](../../crates/adam-runtime/README.md) | The run state machine: `Agent` and `AgentStarter`, the journal, workers, the retry policy, the `Notifier` and `EventSink` ports, child runs and sessions. | the agent loop, the A2A backend, the schedule, the export |
| [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) | `LlmAgent`: a durable model-and-tool loop that implements `Agent`. | the assembly, the UI tools, the MCP tools, the coder |
| [`adam-a2a`](../../crates/adam-a2a/README.md) | The `TaskBackend` port and the A2A 1.0 server over it. | the A2A backend, the service |
| [`adam-a2a-runtime`](../../crates/adam-a2a-runtime/README.md) | `RuntimeTaskBackend`: the A2A backend over the runtime. It also serves steps, usage and streamed text to clients that activated those extensions. | the service, the UI tools |
| [`adam-assembly`](../../crates/adam-assembly/README.md) | Binds a parsed agent folder to agents: tool groups, subagents, hooks. | the facade, the embedded engine |
| [`adam-host`](../../crates/adam-host/README.md) | The process `Role` and `Placement`, and the supervisor that runs components and stops them in order. | the service, the coder |
| [`adam-service`](../../crates/adam-service/README.md) | `serve(ServiceConfig, Agents, shutdown)`: the composition every agent binary shares. | `adam-agent`, `adam-coder` |

## Inside `adam-runtime` and `adam-llm-agent`

The two crates are drawn as components. `adam-llm-agent` is described by concept; its source layout is not part of this page.

```mermaid
---
title: "C4 component view: adam-runtime and the model-and-tool loop of adam-llm-agent"
accTitle: Components of adam-runtime and adam-llm-agent
accDescr: The worker claims a run from the store and steps the agent. The agent is the turn loop of adam-llm-agent, which calls the model and the tools and keeps the history within budget. The runtime journals, signs and commits each transition.
---
flowchart LR
    store[("Store<br/>[port: adam-core]<br/>runs, journal, leases")]
    model["ModelClient<br/>[port: adam-model]<br/>model calls"]

    subgraph rt["adam-runtime"]
        direction TB
        runtime["Runtime<br/>[component]<br/>start, deliver, cancel, view"]
        worker["Worker<br/>[component]<br/>claims due runs, renews leases, commits"]
        journal["Journal<br/>[component: Ctx::step]<br/>records each effect once"]
        seal["Seal<br/>[component]<br/>signs the run head at commit"]
        retry["Retry policy<br/>[component]<br/>backoff, retry_after"]
        sessions["Child runs and sessions<br/>[component]<br/>children report to the parent"]
    end

    subgraph llm["adam-llm-agent"]
        direction TB
        turn["Turn loop<br/>[component: LlmAgent]<br/>model call, then tool calls"]
        tools["Tools<br/>[component]<br/>Tool, ToolSet, ToolSource, concurrency"]
        history["History<br/>[component]<br/>fitting, kept output, paging"]
        compaction["Compaction<br/>[component]<br/>summarises a long history once"]
        images["Images<br/>[component]<br/>pictures in, or one line of text"]
        signing["Turn signing<br/>[component]<br/>signs assistant and tool turns"]
        switch["Model switch<br/>[component]<br/>continue at another model or wire"]
        jobs["Model jobs and waits<br/>[component]<br/>park on a provider job or a refusal"]
    end

    runtime --> worker
    worker -->|claim, commit with CAS| store
    worker -->|step| turn
    worker --> retry
    worker --> seal
    turn --> journal
    journal -->|journaled steps| store
    turn --> tools
    turn --> history
    history --> compaction
    turn --> images
    turn --> signing
    turn --> switch
    turn --> jobs
    turn -->|complete, stream| model
    tools -->|start child| sessions
```

| Concept | What it does | Where it is explained |
|---|---|---|
| Worker | Claims due runs, advances each by one transition, commits with a compare-and-swap on the run's version, and renews the lease while stepping. | [the worker in the runtime view](06-runtime-view.md) |
| Journal | `Ctx::step` records each outcome. A re-execution gets the recorded result and runs no effect twice. | [`adam-runtime`](../../crates/adam-runtime/README.md) |
| Seal | The runtime signs the document it commits as a run's state, and checks the signature when it decodes it. | [`adam-runtime`](../../crates/adam-runtime/README.md) |
| Retry | A `Transient` error is retried with exponential backoff. A `retry_after` hint makes the wait the larger of the two. | [errors](08-crosscutting-concepts.md#errors) |
| Child runs and sessions | A child run tells its parent when it ends. A session is a conversation of child runs of one agent. | [`adam-runtime`](../../crates/adam-runtime/README.md) |
| Turn loop | One model call per turn, then the tool calls it asked for. Every model call and tool call is a journaled step. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| Tools | A tool is a `Tool`; a `ToolSource` adds tools unknown at build time. A turn's calls can run at the same time, up to a limit. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| History, kept output and paging | The history is fitted to the model's budget. A long tool result is kept whole and read back a page at a time. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| Compaction | A history near the budget is summarised once, at a journaled step. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| Images | A model that can see gets the picture. A model that cannot gets one line of text. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| Turn signing | Each assistant and tool turn is signed when it is committed. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| Model switch | A run goes on at another model, gateway or wire. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |
| Model jobs and waits | A run parks on a provider's job, or on a model call the endpoint refused, and tries again later. | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md) |

The loop also calls the ports of [governance](05c-governance-and-support.md): admission around each model and tool call, plugins at the decision points, memory tools and session messages.

## Binaries

| Binary | What it is |
|---|---|
| [`adam-agent`](../../bin/adam-agent/README.md) | The one agent binary, with the profiles `chat` and [`coder`](../../crates/adam-coder/README.md). `adam-coder` is the library of the `coder` profile. Both run over `adam-service`. |
| [`adam-egress`](../../bin/adam-egress/README.md) | The HTTPS-only egress proxy for run pods. It uses `adam-error` and `adam-otel`, and is in the same image. The chart deploys it with the run pods, whose network policy allows nothing else out ([ADR 0042](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0042-run-pods-reach-the-internet-through-an-egress-proxy.md)). |

[Processes, roles and profiles](05d-processes-and-profiles.md) shows what `serve` builds.
