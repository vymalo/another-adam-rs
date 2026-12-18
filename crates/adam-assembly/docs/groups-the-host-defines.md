# Groups the host defines

| `tools_loading` | First request | The rest |
|---|---|---|
| `eager` | every tool the source lists, as `tool_source` gives them | nothing to load |
| `lazy` (the default), `searchable` | the tools the source marks eager (`Listing::eager`; the thread tools mark the contract's own tools and every tool the endpoint lists with `loading: eager`) and, when the source lists anything else, the loader `load__group__mine` | behind `load__group__mine` |

## Groups the host defines

`AgentDef::tool_group(name, note, members)` makes a group of the host's own tools, as the built-in `screen`, `plan` and `web`
groups are: the root of a `searchable` agent has the loader `load__group__<name>` and `find_tools` finds the group by its note; a load
adds the members to the end of the next request. Only members the agent has count, and a group with none is not made. A member the
instructions name still waits for its load (the host chose the group). A name another group has is `Error::GroupName`, a tool in two
groups is `Error::GroupOverlap`, both at `bind`. A `lazy` or `eager` agent offers the members in every request. Tests:
`tests/host_groups.rs`.
