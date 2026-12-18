# Which urgency a run asks for

ADR 0098, slice D10. Every model call of a run asks for one urgency, fixed when the turn is built, most specific first:

| Level | Set by | Applies to |
|---|---|---|
| code that built the agent | `LlmAgentBuilder::urgency(u)` | every run, a person's turn too |
| the agent's folder | `LlmAgentBuilder::folder_urgency(Some(u))` (`urgency:` of its file; the assembly sets it) | runs nobody waits on (`is_unattended`): a schedule firing and its children |
| firing default | `UNATTENDED_URGENCY` (`Deferred`) | the same runs, when the folder is silent |
| otherwise | `Interactive` | a person's turn |

**The floor:** a folder never defers a person's turn. A chat agent whose file says `urgency: bulk` still streams; only the building code can ask otherwise.

The deployment's `urgency_policy` then caps the level (`ceiling`) and sets the `fallback` when the client cannot serve it: the nearest more immediate level, or a refusal of class `Unsupported`.

A call that ran more immediately than asked writes the `adam_model::urgency` log line and carries `Usage::urgency` (`asked`, `served`, `cause`). The `usage/v1` call report says `urgency` `{asked, mechanism, note?}` for every call that asked for more than the stream (`UsageEvent::urgency`). An interactive call carries nothing.

Nothing in the library asks for `Bulk`: the promotion reviewer, memory refinement and labelling make no model call here (see [the model gateway](../../../docs/reference/environment/02-the-model-gateway.md)). Tests: `tests/urgency_defaults.rs`.
