# Embed adam with MCP servers

Part of [embed adam in an application](embed-in-an-app.md).

An agent's `mcp.json` (and a local subagent's) runs in the engine only when **the host allows it**. Turn on the
feature `mcp` of `adam-engine` and give the policy:

```rust
let policy = adam_engine::adam_mcp::McpPolicy::default()
    .allow_stdio(false)          // MCP_ALLOW_STDIO: a local process; off by default
    .call_timeout(std::time::Duration::from_secs(60));
let engine = Engine::builder(store, agent, model, "m").secrets(my_secrets).mcp_policy(policy).start().await?;
```

* **Without `mcp_policy`**, an agent that names a server is refused at `start`: `EngineError::Invalid`.
* **With it**, servers connect at `start`. A kind the policy forbids (`stdio` without `allow_stdio`, plain `http` to
  another machine without `allow_insecure`) or a server that is down fails `start` with `EngineError::Agent`.
* **Secrets** (`${VAR}`, a bearer token) come from `EngineBuilder::secrets`, never from files.
* **`when`**: a server with `when` loads on demand through `load__group__<server>`.
* **Phones**: leave the feature off. It brings the MCP client and TLS, and `allow_stdio` spawns processes.
