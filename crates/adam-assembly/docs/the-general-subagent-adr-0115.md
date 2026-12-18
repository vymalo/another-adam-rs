# The `general` subagent (ADR 0115)

A root whose manifest declares no subagent is bound with one, `general`: [`GENERAL_SUBAGENT`], a copy of the root with a
context of its own. `session_targets` (one function, so the session tools, `session_bounds`, `session_defaults`,
`child_sessions`, `session_starters` and the card agree) names it, and the walk makes its node from the root's: the same
tools (an MCP server is the root's connection, not a new one), prompt, skills, model, limits and plugins; no session tool, so a
copy has no copy, and no self-improvement memory. The manifest and its digest are untouched. A root that declares a subagent
has exactly those, and a subagent that declares none has none. A tool named like a session tool refuses the bind
([`Error::SubagentToolClash`]) in either case. Rounds of the copy work on the model the person picked for the parent's message
(`SessionTools::as_copies`).
