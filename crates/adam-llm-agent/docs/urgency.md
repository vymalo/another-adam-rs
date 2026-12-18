# adam-llm-agent: urgency

ADR 0098, slices D10 and D8. Every model call of a run asks for one urgency, chosen when the turn is built, **most specific first**:

| Level | Set by | Applies to |
|---|---|---|
| code | `LlmAgentBuilder::urgency(u)` | every run, a person's turn too |
| folder | `folder_urgency(Some(u))` (the `urgency:` of the agent file) | only runs **nobody waits on**: a schedule's firing and its children (`is_unattended`) |
| firing default | `UNATTENDED_URGENCY` (`Deferred`) | the same runs, when the folder is silent |
| otherwise | `Interactive` | a person's turn |

**The floor.** A folder never defers a person's turn: a chat agent with `urgency: bulk` still streams. Only the code that builds the agent can ask otherwise.

`urgency_policy` then caps the level (`ceiling`) and sets the `fallback` when the client cannot serve it: the nearest more immediate level, or `Unsupported`. A call served more immediately than asked logs `adam_model::urgency` and sets `Usage::urgency` (`asked`, `served`, `cause`). `usage/v1` adds `urgency {asked, mechanism, note?}` for any call that asked for more than the stream. Nothing here asks for `Bulk`. Tests: `tests/urgency_defaults.rs`.

Off-peak hours: [their page](off-peak.md).
