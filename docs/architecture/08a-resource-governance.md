# Resource governance

What a process may use at once, and what the operating system holds a command to. The blocks are in [governance and support](05c-governance-and-support.md).

## Admission: the budget, the pools and the permit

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

## Confine: the OS limits on a command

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
