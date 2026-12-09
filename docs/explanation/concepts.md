# Concepts

The ideas you need before [the architecture](../architecture/README.md), in one screen. The terms, one line each, are in the
[glossary](../architecture/12-glossary.md). For agents, the file and test evidence: [Concepts: the evidence](../../.agents/docs/explanation/concepts.md).

```mermaid
flowchart LR
    client["A2A client"] --> server["A2A server<br/>adam-a2a"]
    server --> backend["TaskBackend<br/>adam-a2a-runtime"]
    backend --> runtime["Runtime and workers<br/>adam-runtime"]
    runtime -->|"claim, journal, commit"| store[("Store")]
    runtime -.->|"hints"| notifier["Notifier"]
    runtime --> agent["Agent: a folder, or Rust<br/>adam-assembly, adam-llm-agent"]
    agent --> tools["#[tool], skills, subagents, MCP"]
```

**Run, step, journal, lease.** A *run* is one execution of an agent, and its id is the A2A task id. The agent works in
*steps*: each side effect runs inside `ctx.step`, and its outcome is written to the *journal*. After a crash the run is
replayed, recorded outcomes are returned and nothing runs twice. A worker takes a due run with a *lease*, a claim for a
time. The lease only avoids wasted work: correctness is the version check on every commit, so a worker whose lease
expired cannot overwrite newer state. Specified in [the mental model](../architecture/01-introduction-and-goals.md#the-mental-model),
[the worker](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-worker-claim-step-journal-commit) and [the run lifecycle](../architecture/06-runtime-view.md#the-run-lifecycle).

**One agent, one main process.** An agent is a single main process. It may have subprocesses (a run's commands, an MCP
server), never a second main process over the same local state. The state of one agent that lives in a folder or a file,
the self-improvement memory's folder (`SI_MEMORY_DIR`) and a SQLite store's file, is held by an exclusive lock: a second
process that opens the same folder stops at startup (exit 78) and names the folder. More capacity is more agents, each
with its own folder, over the one shared run store; it is never two processes on one folder. The chart follows the rule:
a memory claim cannot be shared by several replicas ([chart README](../../deploy/coder/README.md#one-main-process-per-memory-folder)).

**Store and notifier.** Everything durable goes through the `Store` trait: runs, journal, leases, push configs. There are
PostgreSQL, MongoDB, SQLite and in-memory stores, and `adam-store-testkit` holds the conformance suite every store must
pass. A `Notifier` carries hints between processes ("a run is due"); it is never the truth, polling and the store decide,
and `adam-notify-testkit` holds its suite. Swapping either is a build-time choice. See
[ports and implementations](../architecture/08-crosscutting-concepts.md#ports-and-implementations), [the run store](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#data-the-run-store)
and [signals and events](../architecture/06-runtime-view.md#across-processes-signals-and-events); to write a new store, see the
[store adapters reference](../reference/store-adapters.md).

**Host roles.** One process can be the control plane (the network front), the workers (the loops that claim runs), or
both. `Role` is a closed enum (`all`, `control-plane`, `worker`) and `adam-host` supervises the components of the role;
`adam-service`'s `serve` is the whole process for every binary. See [processes and roles](../architecture/05d-processes-and-profiles.md#processes-and-roles).

**Agent folder.** An agent can be only a folder: `instructions.md` and a card, plus optional `skills/`, `subagents/`,
`commands/` and `mcp.json`. `adam-agent-fs` parses and validates it, `adam-assembly` binds it to a running agent, and the
`adam-agent` binary serves any folder. See [Agent files](../reference/agent-files.md#layout).

**`#[tool]`, skills and subagents.** A Rust function marked `#[tool]` (the `adam-macros` crate) becomes a tool the model
can call. A *skill* is an Agent Skills `SKILL.md` the model loads when it needs it. A *subagent* is another agent file the
parent starts with `subagent_start`. It runs as a durable child run of its own, a round of a session. See
[the `#[tool]` contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract),
[skills at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#skills-at-run-time), [subagents at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#subagents-at-run-time)
and [child runs](../reference/child-runs.md).

**The A2A server and its extensions.** `adam-a2a` serves A2A 1.0 over JSON-RPC and the REST binding, with one handler
behind both. It hands each request to a `TaskBackend`. An *extension* is an optional feature the agent's card lists by
URI (steps, streamed text, usage, ...). A client activates it, and a client that does not know one ignores it. See
[the A2A server](../reference/a2a-server.md), [the path of a task](../architecture/06-runtime-view.md#the-path-of-a-task) and
[Extensions](../reference/extensions.md).
