# adam-acp

An ACP (Agent Client Protocol) client that drives a coding agent over stdio, first of all `opencode acp`, plus a
scripted fake agent for tests. **No crate depends on it now** (the coder stopped using OpenCode, ADR 0038; the owner keeps ACP for later). It is still built and tested.

```rust
let dir = std::path::Path::new("/work/tree");
let client = AcpClient::spawn(AcpCommand::opencode(dir), ClientPolicy::new(dir)).await?;
let session = client.new_session(dir, vec![]).await?;
let mut turn = session.prompt("create hello.txt containing hi".into());
while let Some(update) = turn.next().await { if let AcpUpdate::TurnEnded { .. } = update? { break; } }
client.shutdown().await?;
```

| Item | What |
|---|---|
| `AcpCommand` | the program: `new(program, cwd)`, `opencode(cwd)`, `.arg`, `.env`, `.clear_env()`, `.with_config_content(json)` |
| `ClientPolicy` | `new(fs_root)`, `.with_permission(mode)`. `terminal: true` is unimplemented: `spawn` fails with `AcpError::Config` |
| `PermissionMode` | `AllowWithinRoot` (default), `DenyAll`, `Ask(prompt)` |

The client answers file reads and writes only under `fs_root` (symlink and `..` escapes refused),
`session/request_permission` per mode, and anything else with `method_not_found`. The child gets the parent's
environment plus `.env`, unless `.clear_env()`. No features; no environment variables read.

More: [errors](docs/errors.md), [tests and the fake agent](docs/tests.md). *Unverified:* `opencode acp`'s behaviour comes from OpenCode's sources (ADR 0037).
