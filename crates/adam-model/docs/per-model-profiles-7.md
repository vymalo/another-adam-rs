# Per-model profiles (7)

The rules, all of them refusals at load: a level outside the vocabulary; an unknown wire; a duplicate level (the
list is sorted lowest first); a budget for an undeclared level, a declared level with no budget, or a budget of
`0`; `none` declared with the `thinking_budget` wire, whose shape has no disabled form (a level that means "do not
reason" would send `thinking: {type: enabled, ...}`: leave `none` out or use another wire); an effort outside the
model's levels (a profile's own, or a preset's); an unknown preset; efforts without a
wire, a wire with no efforts, or budgets without `thinking_budget`; a cap of `0`, or above
`maxOutputTokensLimit` (a preset's too); a `contextWindow` of `0` or above 2^53 − 1; a `temperature` range outside 0.0–2.0 or `min > max`; a `fallback` that names itself or a model with no profile; an `extra_body` member the runtime owns (`RESERVED_EXTRA_BODY_KEYS`:
`model`, `messages`, `tools`, `tool_choice`, `stream`, `reasoning_effort`, `max_tokens`,
`max_completion_tokens`). `reasoningEfforts: []` says the model takes no reasoning setting.
`endpoint` is the one member that never refuses the document: a blank, non-string or over-long label
(over `MAX_ENDPOINT_LABEL_LEN`, 128 bytes) is *omitted*, so a card lists no endpoint rather than a
