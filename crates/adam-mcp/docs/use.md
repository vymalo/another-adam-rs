# Use

It is an MCP **client** over the official Rust SDK, [`rmcp`](https://crates.io/crates/rmcp). It connects to
every server of a config at startup, lists their tools, and gives each one back as a `Tool` named
`<server>__<tool>`. Everything that can be wrong with the files, the environment or the policy is found
**when the process starts**; a server that is down is a startup error and not a tool that fails later.

## Use

```rust
use adam_mcp::{Env, McpPolicy, McpServers};

// `config` is the `McpConfig` of an `mcp.json`, as `adam-agent-fs` parsed it.
let servers = McpServers::connect(
    &config,
    &Env::new().var("LINEAR_API_TOKEN", token),   // `${LINEAR_API_TOKEN}` in the file; else `Env::source` (the process environment)
    &McpPolicy::default().allow_stdio(true),      // local processes are refused unless the deployment opts in
)
.await?;                                          // every server connected and listed, or an error

let tools: ToolSet = servers.tools();             // `linear__list_issues`, `fs__read_file`, ...
servers.shutdown().await;                         // or drop the servers and their tools
```

`adam-assembly` does this for each agent (`AgentDef::connect_mcp`); use this crate directly for a client of your
own.
