# The process

![Startup: main calls serve, which loads the folder, assembles agents or only a starter, then runs adam_service::serve until shutdown. Errors leave with exit 78 or 69.](process.svg)

Startup logs one `agent files` line (`source=folder`, `path`, `digest` `sha256:...`, `agent`, `warnings`) and each warning as `path:line: warning: ...`. A mistake in the files stops the process before it connects to anything: exit 78, every finding as `path:line: error: ...` in one `adam-agent failed` line.

A folder that declares `references:` logs one more warning: only the `coder` profile reads them.

| Code | Meaning |
|---|---|
| 0 | clean shutdown |
| 78 | configuration, including the folder and files |
| 69 | a dependency is unreachable (Postgres, an MCP server) |
| 71 | the OS refused something (a port) |
| 70 | internal: a component stopped |
| 1 | anything else |

These are `adam-service`'s. A failure is one structured log line with the whole cause chain, nothing on stderr.

A role with workers connects MCP servers and binds `questions`, `show`, `ui_catalog`, `plan_*` and the thread tools. A control plane builds only the starter (name and init).

Back to [adam-agent](../README.md).
