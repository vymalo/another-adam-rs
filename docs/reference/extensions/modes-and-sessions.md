# Extensions: modes and sessions

Contract links are `https://vymalo.github.io/another-agentic-system/api/<name>`. [Back](../extensions.md).

| Extension | URI | Listed (both agents) | Served | Contract |
|---|---|---|---|---|
| Modes | `https://agents.vymalo.com/a2a/extensions/agent-mode/v1` | when the agent has a file in `modes/` | yes: a message names the mode of its run; the mode narrows tools; `adam-engine` reads `Say::with_mode` | none yet (ANR-979); ADR 0039 |
| Commands | `https://agents.vymalo.com/a2a/extensions/commands/v1` | when the agent has a file in `commands/` or an MCP server prompt | yes | `commands-v1` |
| Child sessions | `https://agents.vymalo.com/a2a/extensions/child-sessions/v1` | when the root agent has a subagent, local or remote | yes | `child-sessions-v1` |
| Schedules | `https://agents.vymalo.com/a2a/extensions/schedules/v1` | only with `A2A_SCHEDULES=true` (off by default); `params`: `kinds`, `maxPerCaller`, `minIntervalSecs`, `maxPromptBytes`, `pause: true` | yes, see [schedules](schedules.md) | none: this repository's own |
| Memory | `https://agents.vymalo.com/a2a/extensions/memory/v1` | only with `A2A_MEMORY=true` (off by default) and `PERSON_MODE` on, by a process that holds the whole memory; `params`: `ops`, `agent` | yes: `places`, `list`, `forget`, `forgetAll`; see [memory](memory.md) | none: this repository's own, [`memory/v1`](../memory-v1.md) |
| Locale | `https://agents.vymalo.com/a2a/extensions/locale/v1` | when `DEFAULT_LOCALE` is set | yes | `locale-v1` |
