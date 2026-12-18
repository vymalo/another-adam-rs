# Write an agent: when it does not start

Part of [write an agent](../write-an-agent.md).

* Exit **78**: the folder or configuration. Each finding is one line, `path:line: error: ...`, in the `adam-agent
  failed` log line.
* Exit **69**: a dependency is down (Postgres, an MCP server).
* The startup line `agent files` names the path and digest of the run.
