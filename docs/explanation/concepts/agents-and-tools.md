# Concepts: agent folder, tools, skills and subagents

Part of [concepts](../concepts.md).

An agent can be only a folder: `instructions.md` and a card, plus optional `skills/`, `subagents/`, `commands/` and
`mcp.json`. `adam-agent-fs` parses it, `adam-assembly` binds it to a running agent, and the `adam-agent` binary
serves any folder ([agent files](../../reference/agent-files/layout.md)).

A Rust function marked `#[tool]` (`adam-macros`) becomes a tool the model can call. A *skill* is an Agent Skills
`SKILL.md` the model loads on need. A *subagent* is another agent file the parent starts with `subagent_start`, as a
durable child run, one round of a session. See
[the `#[tool]` contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#the-tool-contract),
[skills](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#skills-at-run-time),
[subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#subagents-at-run-time) and [child runs](../../reference/child-runs.md).
