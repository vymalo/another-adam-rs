# Environment variables: model profiles, images, MCP servers and logs

One part of the [environment variables](../environment.md) reference.

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_ALIASES_FILE` | the per-model profiles (ADR 0063, ADR 0064): **JSON only for now** (the workspace has no YAML parser), one object with `profiles` (by model id) and `presets` (by name). Details follow the table. | unset: no model has a profile |
| `MODEL_EXTRA_BODY` | JSON object merged into every model request, e.g. `{"reasoning_effort":"medium"}` (on `chat`; on `responses` the level is `reasoning.effort`, from a profile); **not a secret**; may not set `model`, `messages`, `tools`, `tool_choice`, `stream` (on `responses`: `model`, `input`, `instructions`, `tools`, `tool_choice`, `stream`, `store`, `include`, `previous_response_id`). A request's typed reasoning level wins over the members its model's `reasoningWire` would duplicate (ADR 0063 decision 6) | unset |
| `MODEL_ANTHROPIC_AUTH` | how the key is sent on `MODEL_WIRE=anthropic`: `x-api-key` (the API's own header) or `bearer` (`Authorization: Bearer`, for a gateway that takes one). Any other word, or the variable on another wire, exits 78 | `x-api-key` |
| `MODEL_ANTHROPIC_VERSION` | the `anthropic-version` header on `MODEL_WIRE=anthropic` (a word of letters, digits, `-` and `.`). Exits 78 on another wire | `2023-06-01` |
