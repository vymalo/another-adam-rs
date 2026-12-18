# Where it sits (2)

| Item | What |
|---|---|
| `AcpCommand` | the program to spawn: `new(program, cwd)`, `opencode(cwd)`, `.arg(..)`, `.env(k, v)`, `.clear_env()` (start from an empty environment: only what `.env` set), `.with_config_content(json)` |
| `AcpClient` | `spawn(cmd, policy)`, `spawn_with(..)` (with `AcpOptions`), `agent_info()`, `new_session(cwd, mcp_servers)`, `shutdown()`, `kill()` |
| `Session` | `prompt(text)` returns a stream of `AcpUpdate`; `cancel()`; `id()` |
| `AcpUpdate`, `PlanEntry`, `McpServerSpec` | streamed updates (text, thoughts, plan, tool calls, `TurnEnded { stop_reason }`) |
| `ClientPolicy` | `ClientPolicy::new(fs_root)`, `.with_permission(mode)`: the directory the agent may read and write, and how permissions are answered. `terminal: true` is not implemented and makes `spawn` fail with `AcpError::Config` |
| `PermissionMode` (`AllowWithinRoot` default, `DenyAll`, `Ask(prompt)`), `PermissionPrompt`, `StaticPrompt`, `PermissionRequest`, `PermissionDecision`, `PermissionChoice`, `PermissionKind` | how `session/request_permission` is answered |
| `AcpError`, `AcpResult` | errors; `#[non_exhaustive]`, see *Errors* |
