# adam-model: profile refusals

A document is refused at load for any of these:

- a level outside the vocabulary, an unknown wire, a duplicate level;
- a budget for an undeclared level, a declared level with no budget, or a budget of `0`;
- `none` with the `thinking_budget` wire: its shape has no disabled form. Leave `none` out or use another wire;
- an effort outside the model's levels (a profile's or a preset's), or an unknown preset;
- efforts without a wire, a wire with no efforts, or budgets without `thinking_budget`;
- a cap of `0`, or above `maxOutputTokensLimit` (presets too);
- a `contextWindow` of `0` or above 2^53 − 1 (`MAX_CONTEXT_WINDOW`);
- a `temperature` range outside 0.0 to 2.0, or `min > max`;
- a `fallback` that names itself or a model with no profile;
- an `extra_body` member the runtime owns (`RESERVED_EXTRA_BODY_KEYS`: `model`, `messages`, `tools`, `tool_choice`, `stream`, `reasoning_effort`, `max_tokens`, `max_completion_tokens`).

`reasoningEfforts: []` says the model takes no reasoning setting.

`endpoint` never refuses the document. A blank, non-string or over-long label (over 128 bytes, `MAX_ENDPOINT_LABEL_LEN`) is *omitted*, so a card lists no endpoint rather than a guessed one.
