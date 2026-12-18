# adam-mcp

The servers of an agent's `mcp.json` as tools an [`LlmAgent`](../adam-llm-agent/README.md) can call ([agent files](../../docs/reference/agent-files.md), slice S11). [`adam-assembly`](../adam-assembly/README.md) wires it in behind its feature `mcp`.

An MCP **client** over the official SDK, [`rmcp`](https://crates.io/crates/rmcp). It connects to every server at startup and gives each tool back as a `Tool` named `<server>__<tool>`. Bad files, environment or policy, and a server that is down, are **startup errors**, not tools that fail later.

![startup, one server at a time in name order](docs/startup.svg)

## Use

```rust
use adam_mcp::{Env, McpPolicy, McpServers};

let servers = McpServers::connect(
    &config,                                    // an mcp.json
    &Env::new().var("LINEAR_API_TOKEN", token), // for `${LINEAR_API_TOKEN}`
    &McpPolicy::default().allow_stdio(true),    // opt-in for local processes
).await?;
let tools: ToolSet = servers.tools();           // `linear__list_issues`, ...
servers.shutdown().await;
```

`adam-assembly` does this per agent (`AgentDef::connect_mcp`).

## Pages

- [Items](docs/items.md) and [policy](docs/policy.md): the types and every `McpPolicy` default.
- [Endpoint](docs/endpoint.md) and [uploads](docs/uploads.md): thread tools, request signing, `uploads/v1`.
- [Images](docs/images.md): pictures for the model.

Older sections (files, prompts, security, SDK facts, tests): [last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md).
