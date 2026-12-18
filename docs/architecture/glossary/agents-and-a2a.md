# Glossary: agents and A2A

Terms of the agent folder and the A2A server. Runs, steps and stores: [the glossary](../12-glossary.md).

| Term | In one line | ADR |
|---|---|---|
| `#[tool]` | The attribute that makes a function a tool, `crates/adam-macros/src/lib.rs` | none of its own; [agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract) |
| Skill | A `SKILL.md` loaded on demand, `crates/adam-assembly/src/skills.rs` | 0044 |
| Subagent | An agent the parent starts with `subagent_start`, as a session (`crates/adam-llm-agent/src/sessions.rs`) | 0045 |
| TaskBackend | What the A2A server calls, `crates/adam-a2a/src/backend.rs` | 0006 |
| Extension | An optional card feature by URI, `crates/adam-a2a/src/extensions.rs` | 0006 |
