# Cross-cutting concepts

Two concepts apply in every crate: infrastructure sits behind ports, and every error carries a class.

## Ports and implementations

A port is a trait. The core holds a `dyn` handle (`DynStore`, `DynModel`, `DynTaskBackend`,
`DynCodeHost`, ...) and never names an implementation. Swapping happens in `Cargo.toml` and in the
composition root.

```mermaid
classDiagram
    direction LR
    class Store { <<interface>> }
    Store <|.. MemoryStore
    Store <|.. PgStore
    Store <|.. MongoStore
    Store <|.. SqliteStore
    class ModelClient { <<interface>> }
    ModelClient <|.. OpenAiCompatible
    ModelClient <|.. MockModel
    class ModelCredentials { <<interface>> }
    ModelCredentials <|.. StaticBearer
    ModelCredentials <|.. RenewingCredentials
    ModelCredentials <|.. DeviceGrant
    class TaskBackend { <<interface>> }
    TaskBackend <|.. RuntimeTaskBackend
    TaskBackend <|.. InMemoryBackend
    class PushStore { <<interface>> }
    PushStore <|.. StorePushStore
    PushStore <|.. InMemoryPushStore
    class Notifier { <<interface>> }
    Notifier <|.. PgNotifier
    Notifier <|.. LocalNotifier
    class EventSink { <<interface>> }
    EventSink <|.. PgEventSink
    EventSink <|.. BroadcastSink
    EventSink <|.. NoopSink
    class Environment { <<interface>> }
    Environment <|.. Local
    Environment <|.. KubeEnvironment
    class CodeHost { <<interface>> }
    CodeHost <|.. GitHub
    CodeHost <|.. MemoryCodeHost
    class Agent { <<interface>> }
    Agent <|.. LlmAgent
    Agent <|.. CoderAgent
    class Tool { <<interface>> }
    Tool <|.. FnTool
    class Admission { <<interface>> }
    Admission <|.. LocalAdmission
    class RunSource { <<interface>> }
    RunSource <|.. RuntimeSource
    class RecordSink { <<interface>> }
    RecordSink <|.. JsonLines
    class Confine { <<interface>> }
    Confine <|.. NoConfine
    Confine <|.. Rlimits
    Confine <|.. SystemdScope
    class SiMemory { <<interface>> }
    SiMemory <|.. FolderSiMemory
    SiMemory <|.. InProcessSiMemory
    class Memory { <<interface>> }
    Memory <|.. PgMemory
    Memory <|.. MongoMemory
    Memory <|.. RedisMemory
    Memory <|.. InProcessMemory
```

| Port | Defined in | Real implementations | Doubles |
|---|---|---|---|
| `Store` | `adam-core` | `PgStore`, `MongoStore`, `SqliteStore` | `MemoryStore` (reference), `FaultyStore` and `CountingStore` (testkit) |
| `ModelClient` | `adam-model` | `OpenAiCompatible` (`adam-model-openai`, the chat-completions wire), `ResponsesClient` ([`adam-model-responses`](../../crates/adam-model-responses/README.md), the Responses wire, the default of `MODEL_WIRE` since slice W6; `MODEL_WIRE=chat` keeps the other), `AnthropicClient` ([`adam-model-anthropic`](../../crates/adam-model-anthropic/README.md), the Messages wire, `MODEL_WIRE=anthropic`; [ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)), over the HTTP they share in [`adam-model-http`](../../crates/adam-model-http/README.md) | `MockModel`; the suite every wire passes is [`adam-model-testkit`](../../crates/adam-model-testkit/README.md) |
| `ModelCredentials` | `adam-model` | `StaticBearer` (`MODEL_API_KEY`), `DeviceGrant` (`adam-model-oauth`, `MODEL_AUTH=device`); a host's own: a renewed token, a proof, an injector's tag ([ADR 0058](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md)) | `RenewingCredentials` |
| `TaskBackend` | `adam-a2a` | `RuntimeTaskBackend` (`adam-a2a-runtime`) | `InMemoryBackend` (feature `test-util`) |
| `PushStore` | `adam-a2a` | `StorePushStore` (`adam-a2a-runtime`, over the `Store`) | `InMemoryPushStore` (feature `test-util`) |
| `Notifier`, `EventSink` | `adam-runtime` | `PgNotifier`, `PgEventSink` (`adam-notify-postgres`), `BroadcastSink` (in process) | `LocalNotifier`, `NoopSink`, `CollectingSink` |
| `Clock` | `adam-runtime` | `SystemClock` | `ManualClock` |
| `Agent`, `AgentStarter` | `adam-runtime` | `LlmAgent`/`LlmStarter`, `CoderAgent`/`CoderStarter` | test agents |
| `Tool`, `ToolSource` | `adam-llm-agent` | the coder's tools, `FnTool`, MCP tools, `Groups` (`adam-assembly`: the group loaders and their withheld members), `ThreadTools` (`adam-ui`) | test tools |
| `CodeWorkspace` | `adam-code-tools` | `ToolEnv` (`adam-coder`: the slots of a run's workspace) | `DirWorkspace` (`adam-code-tools-testkit`, the reference of its conformance cases) |
| `CodeHost` | `adam-workspace` | `GitHub` (feature `github`) | `MemoryCodeHost` (feature `test-util`) |
| `GitCredentials` | `adam-workspace` | `ScopedToken`, `GitHubApp` (inside `HostScoped`), `StaticToken` | none needed |
| `Environment` | `adam-workspace` | `Local`, `KubeEnvironment` (`adam-env-kubernetes`) | a fake API server and exec seam in the tests |
| `CallBearer` | `adam-mcp` | `GitHubReadBearer` (`adam-coder`) | test bearers |
| `Admission` | `adam-budget` | `LocalAdmission` (`adam-admission-local`): semaphores per pool and per conversation, one token bucket | the conformance suite `admission_conformance!` is the reference |
| `Confine` | `adam-workspace` | `Rlimits`, `SystemdScope` (`adam-confine`, Unix); `best_effort()` picks | `NoConfine`; the suite `confine_conformance!` (`adam-confine-testkit`) is the reference |
| `DeviceState` | `adam-device-state` | none yet: the host pushes its readings, and `adam_budget::Throttled` lowers the admission by them ([ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md) decision 8) | `FakeDevice`, the reference of `device_state_conformance!` |
| `SiMemory` (L1) | `adam-memory` | `FolderSiMemory`, the in-folder store and L1's only one ([ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) decision 2) | `InProcessSiMemory` (reference); `ScopeBlindSiMemory` and `DoubleWritingSiMemory` (testkit, which the suite rejects) |
| `Memory` (L2) | `adam-memory` | `PgMemory` (`adam-store-postgres`, feature `memory`), `MongoMemory` (`adam-store-mongodb`, feature `memory`) and `RedisMemory` (`adam-memory-redis`), ADR 0081 M2b/M2c/M2d | `InProcessMemory` (reference); `ScopeBlindMemory` and `DoubleWritingMemory` (testkit, which the suite rejects) |
| `RunSource` | `adam-export` | `RuntimeSource` (any `Store` through a `Runtime`) | the suite `source_conformance!` (`adam-export-testkit`); `RuntimeSource` over `MemoryStore` is the reference |
| `RecordSink` | `adam-export` | `JsonLines` (any `std::io::Write`: a file, standard output) | the suite `sink_conformance!` (`adam-export-testkit`); `JsonLines` is the reference |
| `PermissionPrompt` | `adam-acp` | none (the default policy needs no prompt) | `StaticPrompt` |

`AgentStarter` is the start-only half of `Agent` (`name`, `init`, `init_continuing`): a process that
only accepts requests registers a starter and never holds the model or credentials.
`Workspaces` (git) and `AcpClient` (a child process) are concrete types, not ports.

Rules the code follows:

* No implementation type appears in a trait signature; a driver error is a boxed `source`.
* A store passes the conformance suite `store_conformance!`; to add a backend, implement `Store` and add
  one line ([testing](../how-to/testing.md#adding-a-backend)).
* The guarantee is the version compare-and-swap in `Store::commit_run`, not the lease.

### Admission: the budget, the pools and the permit

Before a unit of work starts, it asks the process's `Admission` for a seat of its
[`Pool`](../../crates/adam-budget/README.md) ([ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)):
`Pool::ModelCalls` around a model call, `Pool::ToolCalls` around a tool call, and the pools the later
slices add for processes, git, MCP servers and command memory. The **`Permit` is released by dropping
it**, so a cancelled, failed or panicking holder frees its share and nothing releases a permit twice.

```mermaid
stateDiagram-v2
  [*] --> Asked
  Asked --> Admitted: room in the budget
  Asked --> Waiting: no room now
  Waiting --> Admitted: room frees within the wait
  Waiting --> Parked: the wait ran out
  Parked --> Asked: retry_after passes or a slot frees
  Asked --> NeedsPerson: disk budget full
  NeedsPerson --> Asked: space freed or limit raised
  Asked --> Refused: can never fit
  Admitted --> [*]
  Refused --> [*]
```

| Where | What it asks | A refusal does what |
|---|---|---|
| `gate::Admitted`, wrapping the agent's model client | one seat of `Pool::ModelCalls` per `complete`/`stream`, held until the answer or the stream ends; the tokens it estimates when the budget meters them | a full pool is a `RateLimited` model failure with the refusal's `retry_after`, so the run waits and then parks (ADR 0061, ADR 0067) |
| The tool loop (`LlmAgent::drive_one`) | one seat of `Pool::ToolCalls` per call, held until its work ends | the call waits up to a minute and then runs anyway with a warning: **a run never fails because a slot was busy** |
| `commands::run` (`adam-code-tools`) | one seat of `Pool::Processes` per command of this container, held until the process is gone, and the command runs confined (below) | the command waits up to a minute; past it the tool call fails as retryable (`RateLimited`) and the run tries again |

The ceiling comes from the deployment or the device; a folder's or a person's budget is combined with
`Budget::lower`, which takes the smaller value field by field, so nothing built from it can raise what
the deployment allows. In an embedded engine the host's device lowers the admission further, at each ask
and never below one run: `Engine::set_device_state` pushes the readings and `adam_budget::Throttled` applies the
`DeviceRules` table (a battery below 20 % or in low-power mode admits one `Pool::Runs` at a time; a `Serious` or
hotter device holds new `Pool::ModelCalls` and `Pool::ToolCalls` asks, which the tool loop's wait above then lets
through after a minute). `LocalAdmission` is one process: it persists nothing, and two replicas each
admit up to the whole budget (counting them in the store is `StoreAdmission`, undecided).

### Confine: the OS limits on a command

Admission says whether a command may start; the operating system holds it to what it was given. A
command of this container takes a seat, then `Confine::confine` limits it before it starts, and
`Confined::finish` says afterwards whether the OS stopped it ([ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)
decision 6). **A command stopped for a limit is not an error**: the tool result says `stopped: memory limit 2 GB` and the
run goes on, so the model can change approach. adam itself is never stopped.

```mermaid
sequenceDiagram
  participant T as commands::run
  participant A as Admission
  participant C as Confine
  participant P as the command
  T->>A: admit(Processes, root run), waits up to a minute
  A-->>T: Permit
  T->>C: confine(cmd, limits)
  C-->>T: Confined (a scope, or rlimits set in the child)
  T->>P: spawn
  P-->>T: ends, or is stopped by the OS
  T->>C: finish(how it ended)
  C-->>T: Stopped (memory, cpu, file size) or none
  T-->>A: the Permit is dropped
```

| Backend | Enforces | `describe()` |
|---|---|---|
| `SystemdScope` | a transient scope per command: `MemoryMax`, `CPUQuota`, `TasksMax`, plus the rlimits below except the address space | `Full`, or `Partial` naming each controller the user manager does not delegate |
| `Rlimits` | `RLIMIT_FSIZE`, `RLIMIT_NOFILE`, `RLIMIT_CPU`, `RLIMIT_AS` (Linux), `nice` 10, a process group; never `RLIMIT_NPROC` | `Partial`: no CPU share, no process count, address space instead of resident memory |
| `NoConfine` | nothing (an environment that runs the command elsewhere) | `None` |

`adam-coder` probes at start (`adam_confine::best_effort`) and logs what is enforced. macOS and Windows backends are
not built yet.

## Errors

Every library error enum implements `adam_error::Classify`: a variant says **what happened**, its
`ErrorClass` says **what to do**. Retry loops, the A2A error a client sees and the process exit code
decide from the class, never from a variant.

```mermaid
flowchart LR
    subgraph classes["ErrorClass"]
        direction TB
        Transient
        RateLimited
        Conflict
        Invalid
        NotFound
        Rejected
        Unauthenticated
        Unsupported
        Corrupt
        Internal
    end

    Transient & RateLimited & Conflict --> retry["is_retryable: retry<br/>RetryPolicy backoff, or wake at retry_after"]
    Corrupt & Internal --> alert["should_alert: tell an operator"]

    Transient & RateLimited & Conflict --> a1["A2A -32603<br/>backend temporarily unavailable"]
    Invalid & Rejected --> a2["A2A -32602<br/>invalid params"]
    NotFound --> a3["A2A -32001<br/>task not found"]
    Unauthenticated & Unsupported & Corrupt & Internal --> a4["A2A -32603<br/>internal error"]

    Transient & RateLimited & Conflict --> x1["exit 69<br/>EX_UNAVAILABLE"]
    Invalid --> x2["exit 78<br/>EX_CONFIG"]
    Corrupt & Internal --> x3["exit 70<br/>EX_SOFTWARE"]
    NotFound & Rejected & Unauthenticated & Unsupported --> x4["exit 1"]
```

| Class | Retry | A2A error | Exit |
|---|---|---|---|
| `Transient`, `RateLimited`, `Conflict` | yes (backoff; `retry_after`; at once, bounded) | `-32603` backend temporarily unavailable | 69 |
| `Invalid` | no | `-32602` invalid params | 78 |
| `NotFound` | no | `-32001` task not found | 1 |
| `Rejected` | no | `-32602` (`-32002` for a cancel) | 1 |
| `Unauthenticated`, `Unsupported` | no | `-32603` internal error | 1 |
| `Corrupt`, `Internal` | no, and alert | `-32603` internal error | 70 |

The tree of enums and the exit codes are in [Errors](../reference/errors.md).
