# Embed adam with MCP servers

Part of [Embed adam in an application](embed-in-an-app.md).

An agent's `mcp.json` (and a local subagent's own) runs in the engine when **the host allows it**, never because the
agent's files ask. Turn on the feature `mcp` of `adam-engine` and give the policy the server surfaces build from
`MCP_ALLOW_*`:

```rust
let policy = adam_engine::adam_mcp::McpPolicy::default()
    .allow_stdio(false)          // MCP_ALLOW_STDIO: a local process; the default is off
    .call_timeout(std::time::Duration::from_secs(60));
let engine = Engine::builder(store, agent, model, "m").secrets(my_secrets).mcp_policy(policy).start().await?;
```

* **Without `mcp_policy`**, an agent that names a server is refused at `start`: `EngineError::Invalid`.
* **With it**, the servers connect at `start`. A kind the policy does not allow (a `stdio` command without
  `allow_stdio`, plain `http` to another machine without `allow_insecure`) or a server that is down fails `start`
  with `EngineError::Agent`.
* **Secrets** (`${VAR}`, a bearer token) come from `EngineBuilder::secrets`, never from the files.
* **`when`**: a server with `when` loads on demand through the agent's `load__group__<server>` tool.
* **Phones**: the feature is off by default. It brings the MCP client and TLS, and `allow_stdio` spawns processes, so
  leave it off on a target that cannot.
