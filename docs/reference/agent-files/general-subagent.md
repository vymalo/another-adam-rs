# The `general` subagent

An agent whose folder declares no subagent still has one: `general`, a copy of itself with its own context. The assembly
makes it when the agent binds. No file exists for it, so the folder, its digest and a run parked before it existed are
unchanged. An agent that declares a subagent has exactly those, and no `general`; a declared `general` is the declared one.
Only the root has a copy: a subagent that declares none has none, and the copy has none.

| | In `general` |
|---|---|
| Same as the agent | instructions, model and effort, skills, limits, tools (an MCP server's too, over the agent's own connection), plugins, the host's hooks, the access tier, the person's identity, the mode of the message |
| The model | the one the person picked for the message, else the agent's own |
| Not the agent's | the six session tools (a copy never starts a copy), the self-improvement memory, and what only the addressed agent gets: the thread-tools grant (so no `turn_output`, no `ask_agent`, none of the servers a person attached) |
| A call that waits for the person's yes, or `questions` | refused at once, in any mode: nothing shows a helper's question to the person yet, so it would hold the parent for ever |

The six session tools sit behind one loader, `load__group__helpers`, so the first request grows by about 450 bytes. A
folder that declares a helper, or sets `tools_loading: eager`, has them in every request. A folder tool named like a
session tool (`subagent_start`...) stops the load, as in a folder that declares a subagent.
