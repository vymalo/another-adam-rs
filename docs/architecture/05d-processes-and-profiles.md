# Processes, roles and profiles

The processes adam-rs runs as, the roles each can take, and the two agent profiles of the one binary. The crates are in the [building block view](05-building-block-view.md).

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
