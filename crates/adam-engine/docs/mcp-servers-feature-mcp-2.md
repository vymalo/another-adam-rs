# MCP servers (feature `mcp`) (2)

* **Same rules as the servers.** `EngineBuilder::mcp_policy` takes the `adam_mcp::McpPolicy` that `adam-agent` and
  `adam-coder` build from `MCP_ALLOW_STDIO`, `MCP_ALLOW_INSECURE`, `MCP_ALLOW_URL_VARS`, `MCP_MAX_CALL_SECS` and the rest; the
  engine connects with the same `AgentDef::connect_mcp`, so one implementation serves all three. The crate is re-exported as
  `adam_engine::adam_mcp`.
* **Fail closed.** Without `mcp_policy` (or without the feature) `start` refuses such an agent with `EngineError::Invalid`. With it,
  a kind the policy does not allow, an unset `${VAR}` or a server that is down is `EngineError::Agent`, at `start`.
* **Secrets** come from [`EngineBuilder::secrets`], never from files or logs. A server with `when` loads on demand through the
  agent's `load__group__<server>` tool.
* **Tests**: `tests/mcp.rs` (feature `mcp`, over `adam-mcp-testkit`): a call through a server with the host's secret, a kind
  refused, a `when` server loaded on demand.
