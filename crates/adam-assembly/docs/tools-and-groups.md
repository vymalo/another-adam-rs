# Urgency and host tool groups

## Urgency (ADR 0098)

`BoundDef::urgency_policy` gives every agent the deployment's `MODEL_URGENCY_*` (ceiling, fallback,
retention); without it, the policy that asks nothing. An agent file's `urgency:` (`interactive`, `deferred`,
`bulk`; a subagent without one takes its parent's) applies to a run nobody waits on, such as a schedule
firing, **never to a person's turn**. A bad word is `Error::InvalidUrgency`. Tests: `tests/urgency.rs`.

## Groups the host defines

`AgentDef::tool_group(name, note, members)` groups the host's own tools like the built-in `screen`, `plan`
and `web` groups: a `searchable` root gets `load__group__<name>`, and `find_tools` finds the group by its
note. Only members the agent has count; a group with none is not made. A name another group has is
`Error::GroupName`, a tool in two groups `Error::GroupOverlap`, both at `bind`. A `lazy` or `eager` agent
offers the members in every request. Tests: `tests/host_groups.rs`.
