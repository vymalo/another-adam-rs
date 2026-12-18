# Ports of the coder

| Port | Defined in | Implementations | Doubles |
|---|---|---|---|
| `CodeWorkspace` | `adam-code-tools` | `ToolEnv` (`adam-coder`) | `DirWorkspace` (testkit) |
| `CodeHost` | `adam-workspace` | `GitHub` | `MemoryCodeHost` (`test-util`) |
| `GitCredentials` | `adam-workspace` | `ScopedToken`, `GitHubApp` inside `HostScoped`, `StaticToken` | none |
| `Environment` | `adam-workspace` | `Local`, `KubeEnvironment` | fake API server and exec seam |
| `CallBearer` | `adam-mcp` | `GitHubReadBearer` | test bearers |
| `Admission` | `adam-budget` | `LocalAdmission`: semaphores per pool and conversation, one token bucket | `admission_conformance!` |
| `Confine` | `adam-workspace` | `Rlimits`, `SystemdScope`; `best_effort()` picks | `NoConfine`; `confine_conformance!` |
| `DeviceState` | `adam-device-state` | none yet: the host pushes readings, `Throttled` lowers admission (ADR 0065 decision 8) | `FakeDevice` |
| `PermissionPrompt` | `adam-acp` | none (the default policy needs no prompt) | `StaticPrompt` |

[Admission and confine](../08a-resource-governance.md) tell the longer story.
