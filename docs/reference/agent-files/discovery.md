# Discovery rules

- `agent/` exists: one agent, named by frontmatter `name`, else `CARGO_PKG_NAME`.
- Else `agents/<name>/` for each direct child that holds `instructions.md`, named by its directory (it must match `name`
  when one is given).
- Neither: a build error, unless `build()` was given `.optional()`.
- Ignored: dotfiles, `*.test.md`, `__tests__/`, and a directory under `skills/` without `SKILL.md`.

Names come from paths:

| Path | Name |
|---|---|
| `skills/<name>/SKILL.md`, `skills/<name>.md` | skill `<name>` |
| `subagents/<name>.md`, `.agent.md`, `<name>/instructions.md` | subagent `<name>` (file name minus `.md` or `.agent.md`, as Copilot does, unless frontmatter sets `name`) |
| a subagent called `compaction` | no subagent: [the agent's summary prompt](compaction.md) |
| `schedules/a/b.md` | schedule `a/b` |
| `commands/<name>.md` | command `<name>` |
| `modes/<name>.md` | mode `<name>` |

Subagents nest through `subagents/<name>/subagents/...`. Cycles are impossible by construction.
