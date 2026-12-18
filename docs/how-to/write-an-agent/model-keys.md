# Write an agent: model keys

Part of [frontmatter](frontmatter.md).

| Key | What it does |
|---|---|
| `model:` | a gateway alias, when it should not be `MODEL`; `inherit` takes the parent's |
| `reasoning_effort:` | default level: `none`, `minimal`, `low`, `medium`, `high`, `xhigh` or `max`, one the model's profile declares (ADR 0063); a message's `reasoning/v1` wins per turn |
| `urgency:` | how long calls may wait when nobody waits (a schedule's firing): `interactive`, `deferred` (a firing's default) or `bulk` (ADR 0098). It **never defers a person's turn**. `MODEL_URGENCY_CEILING` caps it; without `MODEL_BACKGROUND_WINDOW` the call runs as a chat turn, with a log line. Another word is exit 78; a subagent takes its parent's |
| `model_preset:` | a preset of `MODEL_ALIASES_FILE` (`presets:`) the calls start from (ADR 0064) |
| `model_fallback:` | the alias the run continues on, once, when the endpoint refuses the model as locked (`model_locked`) or over the person's limit (`402`). Not the agent's own alias (ADR 0064) |
