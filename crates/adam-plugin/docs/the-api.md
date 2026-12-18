# The API

`adam-llm-agent` wires a set into the loop: `LlmAgentBuilder::hooks(HookSet)` (or `.plugin(one)`) runs
`message_received` in the step that takes a message in (a step of its own, taken only when a set is
installed), and `before_tool` and `after_tool` **inside** the call's journaled step `tool:<call id>`,
recording the verdict in that step, so a replay that finds it recorded asks no hook again. A hook gets
no `Ctx` and cannot add a step of its own. What a call's step records is `adam_llm_agent::HookedOutput`
(`output`, flattened, plus `hooks` and the rewritten `args`), and what a message's step records is
`MessageDecision` (`text` when a hook rewrote it, `hook` when it was refused); a record written before
hooks existed is a bare output and still decodes. This crate is only the vocabulary: it depends on
neither the loop nor the runtime.

## The API
