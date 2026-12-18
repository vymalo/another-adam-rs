# The idea in six lines

1. **Markdown for what the model reads, Rust for what runs.** `agent/` holds Markdown and JSON only: instructions, skills,
   subagents, `mcp.json`. Tools are `#[tool]` Rust functions in `src/`, so `cargo fmt`, clippy and rust-analyzer work.
2. **The layout is [eve](https://eve.dev)'s:** `agent/instructions.md`, `agent/subagents/`, `agent/skills/`, and
   `agents/<name>/` for several agents in one package.
3. **An agent or subagent file is a Claude Code / GitHub Copilot custom-agent file:** Markdown with YAML frontmatter
   (`name`, `description`, `tools`, `model`, ...), body = system prompt. A file from `.claude/agents/x.md` or
   `.github/agents/x.agent.md` parses unchanged.
4. **Skills are the [Agent Skills](https://agentskills.io/specification) format, unchanged.**
5. **`build.rs` compiles the directory into a static manifest.** The same directory can be read at run time
   (`ADAM_AGENT_DIR`, once, at startup) and a `dev` feature reloads it. One parser and validator serve all three.
6. **Skills and subagents add no durability mechanism.** They run inside the journaled `tool:CALL_ID` step; a subagent is
   a durable child run.
