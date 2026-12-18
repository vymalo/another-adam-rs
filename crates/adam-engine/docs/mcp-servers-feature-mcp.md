# MCP servers (feature `mcp`)

An agent whose files name MCP servers (`mcp.json`, a local subagent's too) runs only when the host allows them:

```rust
let policy = adam_engine::adam_mcp::McpPolicy::default().allow_stdio(true);   // what MCP_ALLOW_* sets in adam-agent
let engine = Engine::builder(store, agent, model, "m").secrets(secrets).mcp_policy(policy).start().await?;
```
