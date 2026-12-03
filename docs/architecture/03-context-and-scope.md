# Context and scope

adam-rs as a black box: who calls it, and what it calls.

## The system and its neighbours

```mermaid
flowchart LR
    client["A2A client<br/>(a chat, an orchestrator)"]
    subgraph process["adam-coder or adam-agent: one process, or split by ROLE"]
        server["A2A server<br/>adam-a2a"]
        runtime["Runtime<br/>adam-runtime"]
        worker["worker<br/>run_worker + Agent.step"]
    end
    store[("Store<br/>Postgres or MongoDB<br/>runs, journal, leases")]
    model["model gateway<br/>OpenAI-compatible"]
    tools["tools<br/>files, git, GitHub, MCP servers"]

    client -->|"JSON-RPC + bearer token"| server
    server -. "SSE events" .-> client
    server --> runtime
    runtime <-->|"compare-and-swap on version"| store
    worker -->|"claim, step, journal, commit"| store
    worker --> model
    worker --> tools
```

A client sends a message; the server stores a task; a worker claims it, calls the model and the tools, and saves
each step. Any worker can resume a run another one left: [the architecture](README.md).

## What crosses each boundary

| Neighbour | What crosses the boundary | Source |
|---|---|---|
| An A2A client: a chat, an orchestrator | JSON-RPC requests with a bearer token in, SSE events out | the diagram above; [the A2A server](../reference/a2a-server.md) |
| The store: PostgreSQL, MongoDB or SQLite | runs, journal and leases; `DATABASE_URL`'s scheme picks the store | [processes and roles](05-building-block-view.md#processes-and-roles) |
| The model: the chat-completions, Responses or Anthropic Messages wire | model calls over HTTP | [the `ModelClient` port](08-crosscutting-concepts.md#ports-and-implementations) |
| GitHub | the coder's code host, behind the `CodeHost` port | [ports and implementations](08-crosscutting-concepts.md#ports-and-implementations) |
| Kubernetes | the run pods of `KubeEnvironment`, behind the `Environment` port | [ports and implementations](08-crosscutting-concepts.md#ports-and-implementations) |
| MCP servers | tools, over stdio or streamable HTTP | [agent files](../reference/agent-files.md) |
| `adam-egress` | the HTTPS traffic of the sandboxes that run an agent's commands, through an allow-list | [`adam-egress`](../../bin/adam-egress/README.md) |
