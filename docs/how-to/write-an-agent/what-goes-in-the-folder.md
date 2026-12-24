# Write an agent: what goes in the folder

Part of [write an agent](../write-an-agent.md).

```text
agent/
├── instructions.md          frontmatter + the system prompt
├── instructions/            optional: more .md files, appended in filename order
├── skills/<name>/SKILL.md   Agent Skills (or skills/<name>.md); loaded on demand
├── subagents/<name>.md      a child run the parent starts with subagent_start (or <name>/instructions.md)
├── subagents/compaction.md  no subagent: what a summary of a long history must keep
├── commands/<name>.md       a prompt template a message invokes by name: `/review acme/app`
└── mcp.json                 MCP servers whose tools the agent gets
```

Edits apply at the next start: the folder is read once. Restart, no rebuild.

**Secrets and endpoints never go in files.** `api_key`, `token`, `secret`, `password` and `base_url` are errors;
`model` is an alias. `${VAR}` exists only in `mcp.json`.

* [Frontmatter](frontmatter.md) and [its limits](frontmatter-limits.md)
* [Subagents](subagents.md)
* [The tools every agent has](built-in-tools.md)
* [MCP, commands and plugins](mcp.md) and [commands and plugins](commands-and-plugins.md)
* [When it does not start](when-it-does-not-start.md)
