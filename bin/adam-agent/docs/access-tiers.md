# Access tiers under `chat`

| Tool | Needs |
|---|---|
| file tools that write | `edits` |
| tools that look, read or ask | `plan` |
| MCP tool named `get_`, `list_`, `search_`, `read_` | `plan` |
| other MCP tool, or an unknown tool | `auto` |

With the default cap, a message that names no tier changes nothing. A person who picks `plan` or `edits` has every other call refused with the reason.

A host that builds `WorkerParts` by hand adds `max_access_tier` (`adam_a2a::AccessTier`, `Auto` in the binary).

Profiles: [profiles](profiles.md). Back to [adam-agent](../README.md).
