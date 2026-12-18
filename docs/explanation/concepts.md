# Concepts

The ideas you need before [the architecture](../architecture/README.md). The terms, one line each:
[glossary](../architecture/12-glossary.md). For agents: [the evidence](../../.agents/docs/explanation/concepts.md).

![A client's request reaches the runtime](concepts/overview.svg)

The runtime claims, journals and commits to the Store. It takes hints from a Notifier. It runs the agent: a folder or Rust, with its tools, skills, subagents and MCP servers.

* [Run, step, journal, lease](concepts/run-step-journal-lease.md)
* [One agent, one main process](concepts/one-agent-one-main-process.md)
* [Store and notifier](concepts/store-and-notifier.md)
* [Host roles](concepts/host-roles.md)
* [Agent folder, tools, skills and subagents](concepts/agents-and-tools.md)
* [The A2A server and its extensions](concepts/the-a2a-server.md)
