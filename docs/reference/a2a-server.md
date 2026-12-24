# The A2A server: what a client sees

How a task looks from outside. The request path is in [Architecture](../architecture/runtime/01-the-path-of-a-task.md).
Code: `crates/adam-a2a` (server), `crates/adam-a2a-runtime` (backend). Extensions: the `adam-a2a-extensions` skill, ADR 0006. For agents: [the agent page](../../.agents/docs/reference/a2a-server.md).

- [Methods and what turns them on](a2a-server/methods.md)
- [Two bindings, one handler](a2a-server/bindings.md)
- [HTTP+JSON details](a2a-server/http-details.md)
- [The revision activity endpoint](a2a-server/revision-activity.md)
- [The procedures on `/rpc`](a2a-server/rpc.md)
- [The `/rpc` schema](a2a-server/rpc-schema.md)
- [Who the user is](a2a-server/user.md)
- [An agent that calls another agent](a2a-server/agent-to-agent.md)
- [ListTasks](a2a-server/list-tasks.md)
- [A run a safety check stopped](a2a-server/safety-stop.md)
- [The extended card and the document](a2a-server/extended-card.md)

Sections that left this page (push notifications, card signature, follow-ups, steps, extensions, streams) are in
