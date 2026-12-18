# Agent files and `#[tool]`

The reference for agents written as Markdown folders plus `#[tool]` functions. The task view is
[Write an agent](../how-to/write-an-agent.md). The owner's decisions D1 to D6 (accepted 2026-09-29) are on
[the agent page](../../.agents/docs/reference/agent-files.md). Third-party facts are *verified* (date, source) or *unverified*.

Goal: agents, skills and more in plain Markdown, tools in code through macros. Where a standard exists, adam-rs follows it.

- [The idea in six lines](agent-files/idea.md)
- [Layout](agent-files/layout.md) and [discovery rules](agent-files/discovery.md)
- [The `general` subagent](agent-files/general-subagent.md)
- [Build time: `build.rs` and `include_agent!`](agent-files/build-time.md)
- [Run-time folders](agent-files/run-time-folders.md)

Other sections (file formats, parsing, `#[tool]`, binding, skills, subagents, MCP, dev reload, mapping, open questions)
are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md).
