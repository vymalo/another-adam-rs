# adam-model-anthropic: request parameters

| adam | Messages |
|---|---|
| `tools` | `{name, description, input_schema}`. With tool search, its tool is first |
| `tool_choice` | `auto` for `Auto` **and `Allowed`**, `none`, `any` for `Required`, or `{"type":"tool","name"}`. An allowed subset is never sent, because a changed `tool_choice` invalidates the messages cache. The loop's call-time refusal enforces tier and modes (ADR 0097) |
| `max_output_tokens`, `temperature`, `top_p` | `max_tokens` (default if absent), `temperature`, `top_p`. API version `2026-10-21` rejects the last two |
| `metadata` | only `user_id` |
| `reasoning_effort` | `output_config.effort` (`minimal` is `low`). `none` is `thinking: {"type":"disabled"}`. With a `thinking_budget` wire, `thinking: {"type":"enabled","budget_tokens":n}`, refused unless `n` is below `max_tokens` |
| `prompt_cache_key` | not sent: the API has none |

A level replaces the extra body's `thinking`. Under `thinking_budget` only `thinking.type` and `thinking.budget_tokens` are overwritten, so a gateway's `clear_thinking` stays.
