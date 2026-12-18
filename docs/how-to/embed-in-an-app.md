# Embed adam in an application

`adam-engine` runs adam-rs inside an application (a desktop or phone app): no server, no protocol, nothing on the
network of its own (ADR 0047). To host agents in a server that serves A2A, read [Embed adam](embed-adam.md).

The engine is a typed Rust API over adam's runtime, on the host's tokio runtime. Call `Engine::builder(store, agent, model, alias)`, then `start`. Then use `send`, `steer`, `answer`, `answer_questions`, `approve`, `cancel`, `list`, `get`, `events` and `shutdown`. No A2A type is in a signature. Every call is the code the A2A server calls.

* [What the host gives](embed-in-an-app/what-the-host-gives.md)
* [Model profiles and reasoning level](embed-in-an-app/model-profiles-and-reasoning.md)
* [Tiers, tools and hooks](embed-in-an-app/tiers-tools-and-hooks.md)
* [A restart that claims its runs](embed-in-an-app/restart-and-worker-id.md)
* [The example](embed-in-an-app/the-example.md) and [compiling the agent in](embed-in-an-app/compile-the-agent-in.md)
* [How events work](embed-in-an-app/events.md)
* [Approvals](embed-in-an-app/approvals.md)
* [Questions](embed-in-an-app/questions.md)
* [A local agent over the person's directory](embed-a-local-agent.md)
* [MCP servers](embed-with-mcp-servers.md)
* [Not there yet](embed-in-an-app/not-there-yet.md)

Every library crate's API is on the site: [Rust API](../rust/adam/index.html){target="_self"}. For agents:
[the evidence and the proofs](../../.agents/docs/how-to/embed-in-an-app.md).
