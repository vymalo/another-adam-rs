# The conversation's attached tools (ADR 0066, slice S2)

`BoundDef::urgency_policy(UrgencyPolicy)` gives every agent the deployment's `MODEL_URGENCY_*` (ceiling, fallback, retention);
without it the policy that asks nothing. The `urgency:` key of an agent's file (`interactive`, `deferred` or `bulk`, any case;
a subagent without one takes its parent's) becomes `AgentInfo::urgency` and `LlmAgentBuilder::folder_urgency`, which applies
to a run nobody waits on (a firing of a schedule) and **never to a person's turn**. A word that is not one is refused by the
loader and, for a definition made in code, by `model` with `Error::InvalidUrgency`. `AgentInfo` gains the public field
`urgency`. Tests: `tests/urgency.rs`.

## The conversation's attached tools (ADR 0066, slice S2)

`BoundDef::attached_tools(source)` gives every agent the tools of the servers attached to the conversation (the thread
tools, `adam_ui::Ui::source()`), in the same place among the sources as `tool_source` would. What the agent sees follows its
`tools_loading`:
