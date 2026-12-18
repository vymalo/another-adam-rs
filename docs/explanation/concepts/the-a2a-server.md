# Concepts: the A2A server and its extensions

Part of [concepts](../concepts.md).

`adam-a2a` serves A2A 1.0 over JSON-RPC and the REST binding, with one handler behind both, and hands each request to a
`TaskBackend`. An *extension* is an optional feature the agent's card lists by URI (steps, streamed text, usage, ...).
A client activates it; a client that does not know one ignores it. See [the A2A server](../../reference/a2a-server.md),
[the path of a task](../../architecture/06-runtime-view.md#the-path-of-a-task) and
[extensions](../../reference/extensions.md).
