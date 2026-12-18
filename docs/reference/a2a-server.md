# The A2A server: what a client sees

How a task looks from outside. The request path is in [Architecture](../architecture/06-runtime-view.md#request-in-events-out).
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
- [The extended card and the document](a2a-server/extended-card.md)

Sections that left this page (push notifications, card signature, follow-ups, steps, extensions, streams) are in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md).
