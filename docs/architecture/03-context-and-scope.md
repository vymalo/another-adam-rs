# Context and scope

adam-rs as a black box: who calls it, and what it calls.

![The A2A client talks to the server over JSON-RPC. The runtime and the worker share the store. The worker calls the model and the tools.](img/context.svg)

A client sends a message, the server stores a task, a worker claims it, calls the model and the tools, and saves each step. Any worker can resume a run another one left.

| Neighbour | What crosses the boundary |
|---|---|
| A2A client | JSON-RPC with a bearer token in, SSE events out ([the A2A server](../reference/a2a-server.md)) |
| Store | runs, journal, leases; the scheme of `DATABASE_URL` picks PostgreSQL, MongoDB or SQLite |
| Model | calls over the chat-completions, Responses or Messages wire |
| GitHub | the coder's code host, behind `CodeHost` |
| Kubernetes | run pods of `KubeEnvironment`, behind `Environment` |
| MCP servers | tools over stdio or streamable HTTP ([agent files](../reference/agent-files.md)) |
| `adam-egress` | HTTPS from the sandboxes, through an allow-list ([README](../../bin/adam-egress/README.md)) |

The ports are on [ports](crosscutting/01-ports-of-the-core.md).
