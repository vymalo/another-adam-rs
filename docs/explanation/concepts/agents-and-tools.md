# Concepts: agent folder, tools, skills and subagents

Part of [concepts](../concepts.md).

An agent can be only a folder: `instructions.md` and a card, plus optional `skills/`, `subagents/`, `commands/` and
`mcp.json`. `adam-agent-fs` parses it, `adam-assembly` binds it to a running agent, and the `adam-agent` binary
serves any folder ([agent files](../../reference/agent-files.md#layout)).

A Rust function marked `#[tool]` (`adam-macros`) becomes a tool the model can call. A *skill* is an Agent Skills
`SKILL.md` the model loads on need. A *subagent* is another agent file the parent starts with `subagent_start`, as a
durable child run, one round of a session. See
the `#[tool]` contract,
skills,
subagents and [child runs](../../reference/child-runs.md).
