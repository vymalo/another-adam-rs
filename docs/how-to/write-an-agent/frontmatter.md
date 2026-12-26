# Write an agent: frontmatter

Part of [what goes in the folder](what-goes-in-the-folder.md). Model keys: [model keys](model-keys.md).

| Key | What it does |
|---|---|
| `name` | the registered name and **the key of the stored runs**: renaming strands the old runs |
| `description` or `card.description` | the A2A card needs one |
| `card:` | `name`, `skills` (`id`, `name`, `description`, `tags`, `examples`); the URL is `PUBLIC_URL` |
| `current_date:` | `true` names today's date (UTC) to the model with every call. A subagent takes its parent's; without the key, no date is sent |
| `limits:` | [see limits](frontmatter-limits.md) |
| `vars:` | defaults for `{{placeholders}}`; an undeclared or unused one stops startup |
| `skills:`, `preload_skills:` | which skills the model sees, and which go in the prompt whole |
| `session:` | subagent only: `mode` (`one_shot`, `sealed`, `open`) is the default and the widest a `subagent_start` may ask; `wait` is a default (ADR 0089; [agent files](../../reference/agent-files.md)) |
| `plugins:` | [hooks the deployment compiled in](commands-and-plugins.md) |
| `tools:` | a selection; `linear__*` takes a server's tools; an unknown name is refused with a suggestion |
| `tools_loading:` | [see tool loading](tool-loading.md) |
