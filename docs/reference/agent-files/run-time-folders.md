# Run-time folders

A deployment can change what an agent says and offers (instructions, card, skills, subagents, `mcp.json`) without a build. The binary reads a folder at start (ADR 0004).

- `AgentFolder::load(path)` in `adam-assembly` is the mechanism: one agent, warnings returned, errors refused, plus the
  digest. `agent_dir_from_env()` reads `ADAM_AGENT_DIR`. A binary that embeds a copy falls back to it when the variable is
  unset (`adam-coder`).
- The folder is read **once**. No watcher: a release image stays as it was, and the next start applies an edit.
- `adam-agent` (ADR 0005) serves *any* folder. A chat assistant or a researcher on a web-search MCP server is a folder
  (`dev/agents/assistant/agent/`), not a crate; its only deployment step is mounting it.

Why this format: the layout is eve's and the file format is the Claude Code and Copilot custom agent. The six decisions, with the rejected alternatives, are on [the agent page](../../../.agents/docs/reference/agent-files.md).
