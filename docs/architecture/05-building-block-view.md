# Building block view

The parts of adam-rs: its crates, the processes they run as, and the two agents it ships.

## The crate map

An arrow means "depends on". Solid arrows are `[dependencies]`; dotted arrows are optional features.
The picture is a selection: nearly every crate also depends on `adam-error`, and the test kits
(`adam-store-testkit`, `adam-notify-testkit`, `adam-mcp-testkit`, `adam-code-tools-testkit`, `adam-export-testkit`, `adam-agent-fixture`) are left out.

```mermaid
flowchart TB
    subgraph bins["Binaries (bin/)"]
        coder["adam-coder<br/>(library: the coder profile)"]
        agent["adam-agent<br/>(binary: chat, coder)"]
        egress["adam-egress"]
    end
    subgraph svc["Composition"]
        service["adam-service"]
    end
    subgraph agents["Agents and authoring"]
        ui["adam-ui"]
        facade["adam"]
        asm["adam-assembly"]
        mcp["adam-mcp"]
        agentfs["adam-agent-fs"]
        macros["adam-macros"]
        llm["adam-llm-agent"]
    end
    subgraph runtime["Runtime"]
        a2art["adam-a2a-runtime"]
        rt["adam-runtime"]
        pgn["adam-notify-postgres"]
        sched["adam-schedule"]
        export["adam-export"]
    end
    subgraph contracts["Contracts"]
        a2a["adam-a2a"]
        core["adam-core"]
        model["adam-model"]
        host["adam-host"]
    end
    subgraph impls["Implementations"]
        pg["adam-store-postgres"]
        mongo["adam-store-mongodb"]
        sqlite["adam-store-sqlite"]
        openai["adam-model-openai"]
        responses["adam-model-responses"]
        anthropic["adam-model-anthropic"]
        modelhttp["adam-model-http"]
        oauth["adam-model-oauth"]
        ws["adam-workspace"]
        codetools["adam-code-tools"]
        lsp["adam-lsp"]
        gitsb["adam-git-sandbox"]
        kube["adam-env-kubernetes"]
        acp["adam-acp"]
    end

    agent --> coder
    coder --> service
    coder --> ui
    coder --> facade
    coder --> ws
    coder --> codetools
    coder --> lsp
    codetools --> ws
    coder --> kube
    coder --> acp
    agent --> service
    agent --> ui
    agent --> facade
    service --> a2art
    service --> host
    service --> openai
    service --> oauth
    service --> pg
    service --> pgn
    service -.-> mcp
    service -.-> agentfs
    a2art --> a2a
    a2art --> rt
    ui --> a2art
    ui --> llm
    ui --> mcp
    facade --> asm
    facade --> llm
    facade --> agentfs
    facade -.-> macros
    asm --> agentfs
    asm --> llm
    asm -.-> mcp
    asm -.-> a2a
    mcp --> llm
    mcp --> agentfs
    mcp --> rt
    llm --> rt
    llm --> model
    rt --> core
    pgn --> rt
    sched --> rt
    export --> rt
    export --> llm
    coder --> export
    agent --> export
    sched --> agentfs
    pg --> core
    mongo --> core
    sqlite --> core
    openai --> modelhttp
    responses --> modelhttp
    anthropic --> modelhttp
    responses --> model
    anthropic --> model
    modelhttp --> model
    openai --> model
    ws --> gitsb
    kube --> ws
```

| Layer | Crates | Job |
|---|---|---|
| Contracts | [`adam-error`](../../crates/adam-error/README.md), [`adam-core`](../../crates/adam-core/README.md), [`adam-model`](../../crates/adam-model/README.md), [`adam-a2a`](../../crates/adam-a2a/README.md), [`adam-host`](../../crates/adam-host/README.md) | Error classes, the `Store` port and run types, the `ModelClient` port, the `TaskBackend` port with the A2A 1.0 server, the process `Role` and `Placement` with a supervisor. |
| Implementations | `adam-store-postgres`, `adam-store-mongodb`, `adam-store-sqlite`, `adam-model-openai`, [`adam-model-responses`](../../crates/adam-model-responses/README.md), [`adam-model-anthropic`](../../crates/adam-model-anthropic/README.md), [`adam-model-http`](../../crates/adam-model-http/README.md), [`adam-model-oauth`](../../crates/adam-model-oauth/README.md), [`adam-workspace`](../../crates/adam-workspace/README.md), [`adam-code-tools`](../../crates/adam-code-tools/README.md) (the file and command tools as a library, ADR 0047; moving out of the coder in steps), [`adam-git-sandbox`](../../crates/adam-git-sandbox/README.md), [`adam-env-kubernetes`](../../crates/adam-env-kubernetes/README.md), [`adam-acp`](../../crates/adam-acp/README.md), `adam-notify-postgres` | Each in a crate of its own, so a binary links only what it uses. |
| Language servers | [`adam-lsp`](../../crates/adam-lsp/README.md) | The coder's language-server client (the table of servers, JSON-RPC, positions, the per-run server registry), over `adam-code-tools`; the three tools stay in `adam-coder`. |
| Runtime | [`adam-runtime`](../../crates/adam-runtime/README.md), [`adam-a2a-runtime`](../../crates/adam-a2a-runtime/README.md), [`adam-service`](../../crates/adam-service/README.md), [`adam-schedule`](../../crates/adam-schedule/README.md) (a folder's schedules, [ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md): when they are due, the ids of their firings, each agent's scheduler `<agent>/adam.schedule` and `reconcile`; `adam-agent` and the coder run them with a `schedules` worker component, `reconcile_until_stopped`, and `adam-engine` with one `reconcile` at `start`), [`adam-export`](../../crates/adam-export/README.md) (runs as training records, [ADR 0087](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md): one JSON Lines record per run in the chat shape, from one or several sources into one sink (both ports, with [`adam-export-testkit`](../../crates/adam-export-testkit/README.md)), read through the runtime by the binaries' `export` subcommand; see [Export runs for training](../how-to/export-runs-for-training.md)) | The run state machine, journal, workers and retry policy; the A2A backend over it; the composition every agent binary shares; the export of runs. |
| Agents and authoring | [`adam-llm-agent`](../../crates/adam-llm-agent/README.md), [`adam-ui`](../../crates/adam-ui/README.md), [`adam-mcp`](../../crates/adam-mcp/README.md), [`adam-agent-fs`](../../crates/adam-agent-fs/README.md), [`adam-assembly`](../../crates/adam-assembly/README.md), [`adam-macros`](../../crates/adam-macros/README.md), [`adam`](../../crates/adam/README.md) | The model-and-tools loop; the screen's tools; MCP tools; the agent-folder parser; binding a folder to agents; `#[tool]`; the facade. See [Write an agent](../how-to/write-an-agent.md). |
| Embedded | [`adam-engine`](../../crates/adam-engine/README.md) | adam-rs in an application with no server and nothing on the network of its own ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)): the embedded set, the runtime and its agent crates with `adam-a2a`'s `server`, `adam-a2a-runtime`'s `push` and `adam-ui`'s `thread-tools` off, checked by `tools/embedded-deps/check.sh`. Its API (slice 4: send, steer, answer, cancel, list, over `RuntimeTaskBackend` and a store and a model the host gives) is built; its stream of events is not yet. |
| Binaries | [`adam-agent`](../../bin/adam-agent/README.md) (profiles `chat` and [`coder`](../../crates/adam-coder/README.md)), [`adam-egress`](../../bin/adam-egress/README.md) | The one agent binary with its two profiles (`adam-coder` is the library of the `coder` one), over `adam-service`; and the HTTPS-only egress proxy for run pods, which uses only `adam-error` and is in the same image; the chart deploys it with the run pods, whose network policy allows nothing else out ([ADR 0042](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0042-run-pods-reach-the-internet-through-an-egress-proxy.md)). |

`adam-env-kubernetes` also ships the `adam-kube-exec` binary. `adam-git-sandbox` ships the server `adam-git-sandbox` and
the relay `adam-git`, and its client is what `adam-workspace` sends the coder's local `git` through: the git commands that
carry no credential run in a container that holds no secret, because git runs what a repository's configuration names
(see [its README](../../crates/adam-git-sandbox/README.md); off unless `GIT_SANDBOX_SOCKET` is set, which the chart does for the
coder pod with run pods, running the server as a second container of that pod with the same work volume, the same user and no
secret, for [ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md)'s open decision 6: [the chart's
section](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-git-sandbox)). The workspace is `crates/*` and `bin/*`
(root `Cargo.toml`): a new crate joins by adding a directory with a `README.md`.

## Processes and roles

`adam-service`'s `serve(ServiceConfig, Agents, shutdown)` is the whole process. A binary builds its
agent and hands over `Agents { name, card, register, options }`; `serve` chooses the store from
`DATABASE_URL` (Postgres, MongoDB or SQLite), connects it, builds
the runtime, the A2A router and the signals, and registers the components of the role with an
`adam_host::Host`. `main` is `serve(Config::from_env(), sigterm)`.

```mermaid
flowchart LR
    env["Config::from_env()<br/>environment variables, ROLE included"] --> serve

    subgraph serve["adam-coder (coder profile): serve()"]
        direction LR
        subgraph wcfg["roles that run workers (all, worker): Config::worker is Some, build_agent()"]
            direction LR
            mdl["ModelConfig::client<br/>OpenAiCompatible as DynModel"]
            creds["ScopedToken, or HostScoped over GitHubApp<br/>inside RedactingCredentials<br/>as DynGitCredentials"]
            wsp["Workspaces::new<br/>allow_hosts, allow_local"]
            gh["GitHub::new(creds)<br/>as DynCodeHost"]
            tenv["ToolEnv<br/>workspaces + code host + settings + Redactor"]
            mcp["AgentDef::connect_mcp<br/>the folder's mcp.json, McpSettings policy"]
            agent["CoderAgent::try_from_def<br/>model + ToolEnv + MCP tools"]
        end
        starter["CoderStarter + the helpers' starters (AgentDef::session_starters)<br/>name + init only<br/>(role control-plane: no model, no GitHub)"]
        agents["Agents { name, card, register, options, child_sessions }"]
    end

    subgraph svc["adam-service: serve(ServiceConfig, Agents, shutdown)"]
        direction LR
        pg["DATABASE_URL's scheme:<br/>PgStore (lazy, ping + migrate),<br/>SqliteStore (open + migrate) or<br/>MongoStore (connect + migrate)"]
        pgn["Postgres only: PgNotify::new(store pool, PgConfig, BroadcastSink)<br/>LiveSignals: PgEventSink + PgNotifier<br/>SQLite: LocalNotifier; MongoDB: polling"]
        service["Service::new_with(register(Runtime::builder(store)), name, options, live)"]
        rtm["Runtime<br/>the store's EventSink and Notifier"]
        bk["RuntimeTaskBackend"]
        router["A2aServer::router<br/>card + backend + AuthConfig"]
        cp["control-plane component a2a-server<br/>axum::serve"]
        wrk["worker component worker<br/>Runtime::run_worker"]
        ntf["component notify<br/>PgNotify::run<br/>(worker component in all and worker,<br/>control-plane component in control-plane)"]
        hlt["worker component health<br/>A2aServer::health_router<br/>(role worker only)"]
        host["Host::new(role)<br/>.run(shutdown)"]
    end

    serve --> svc
    creds --> wsp
    creds --> gh
    wsp --> tenv
    gh --> tenv
    tenv --> agent
    mdl --> agent
    mcp --> agent
    agent -- "all, worker" --> agents
    starter -- "control-plane" --> agents
    agents --> service
    pg --> service
    pg -- "pool" --> pgn
    pgn --> service
    pgn --> ntf
    service --> rtm
    service --> bk
    bk --> router
    router --> cp
    rtm --> wrk
    cp --> host
    wrk --> host
    ntf --> host
    hlt --> host
```

| `ROLE` | Components | Needs |
|---|---|---|
| `all` (default) | `a2a-server`, `worker`, `notify` in one process | every variable |
| `control-plane` | `a2a-server`, `notify`, over a runtime that has only the agent's starter and its helpers' starters (`AgentDef::session_starters`; starts, delivers, cancels and views runs; never steps) | `DATABASE_URL`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`; no model, GitHub or workspace variable |
| `worker` | `worker`, `notify`, `health` (`GET /healthz` on `LISTEN_ADDR`, no A2A) | everything except `A2A_BEARER_TOKENS` and `PUBLIC_URL` |

* The roles meet in the store (the record and its CAS, the leases) and in `NOTIFY` ([below](06-runtime-view.md#across-processes-signals-and-events)).
* On SIGTERM `Host` stops the control plane first (open streams get 10 s), then the workers with no
  bound, so they finish and commit the steps they are in. A component that stops on its own stops the
  others in the same order and the process exits 70 naming it.
* Several `adam-agent` processes with different folders can share one database: runs are scoped by the
  agent's name.

## The two profiles

| | `coder` ([`adam-coder`](../../crates/adam-coder/README.md)) | `chat` ([`adam-agent`](../../bin/adam-agent/README.md), the default) |
|---|---|---|
| Does | Adam: answers, researches, writes documents, and takes a coding task to a verified pull request | serves **any agent folder** |
| Tools | the coder's 17 own tools (workspace, files, checks, git, pull request) plus the screen's `questions`, `show`, `ui_catalog` and the plan's `plan_work`, `plan_check`, `plan_add` | the folder's MCP and skill tools, the screen's and the plan's tools, one per subagent |
| Needs | model, GitHub, a workspace | a model; no workspace, no GitHub |
| State | Postgres, plus files under `WORKSPACE_ROOT` | Postgres |
| Prompt and card | `crates/adam-coder/agent` (embedded, or `ADAM_AGENT_DIR`) | `ADAM_AGENT_DIR`, required |

One binary, `adam-agent`, runs either, chosen by `ADAM_PROFILE` (ADR 0109); the coder image `ghcr.io/vymalo/another-adam-rs/coder` carries it with the toolchains the `coder` profile needs. How the coder works: [The coder agent](../reference/coder-agent.md).
Deploying it: [guide](../how-to/deploy-the-coder.md). `adam-agent` has no embedded agent
([ADR 0005](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0005-one-binary-serves-any-agent-folder.md)).
