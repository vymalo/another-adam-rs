# Overview (4)

`adam::EXTRA_MCP_FILE_ENV` (`ADAM_EXTRA_MCP_FILE`) and `adam::extra_mcp_file_from_env()` name a file of extra MCP servers, in
the shape of `mcp.json`, that a binary adds to the agent's own with `AgentDef::with_extra_mcp_file` (a name both have is an
error; `AgentDef::mcp_env_references` lists the `${VAR}` names of every local agent's servers). No feature for those;
connecting the servers is the feature `mcp`. See
[extra MCP servers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#extra-mcp-servers-adam_extra_mcp_file) and
ADR 0018. `adam::agent_fs::McpServer`
has the field `optional` (`optional: true` in the file: a server that may be missing at startup).
