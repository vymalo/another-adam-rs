# Write an agent: tools in Rust

Part of [write an agent](../write-an-agent.md).

```rust
use adam::prelude::*;

/// Ask the person who gave you the task a question and wait for the answer.
#[tool]
pub async fn ask_name(
    /// What you need to know
    question: String,
) -> Result<ToolOutput, ToolError> { /* ... */ }

let tools = tools![AskName];
```

The doc comment is the description for the model; parameter comments describe the properties. The schema is generated. The call runs inside the journaled step: write tools **safe to repeat**.

Calls of one turn run at the same time (default 10). A tool that shares something says so:
`#[tool(parallel = "read", path = "path")]`, `"write"`, `"independent"`, or `access = my_fn`. A tool that says nothing
runs alone, after the calls before it (ADR 0049).

`ToolError::Transient` or `Retryable` is retried by the runtime's policy or the tool's own:
`#[tool(retry(attempts = 3, backoff = "1s", on = ["rate-limited"]))]` (ADR 0061). A folder sets it per tool:
`retry: { web_search: { attempts: 5, backoff: 2s, on: [rate-limited] } }`, and that wins.

Embed the folder with `adam_agent_fs::build("agent").emit()` in `build.rs` and `adam::include_agent!()`. Bind it:
`AgentDef::from_manifest(AGENT)?.bind(tools)?.state(env).model(model, alias)?`. The full contract:
[agent files and `#[tool]`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#the-tool-contract).
