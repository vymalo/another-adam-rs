# API at a glance (2)

| `.with_thinking(Option<Thinking>)` | always send this `thinking` member: `Adaptive(display)`, `Enabled { budget_tokens }` or `Disabled`; absent by default |
| `.with_default_max_tokens(n)` | the `max_tokens` of a request with no output cap (the API requires one): 16384 |
| `.with_extra_body(map)` | members merged into every request; `model`, `max_tokens`, `system`, `messages`, `tools`, `tool_choice` and `stream` are refused (`ReservedBodyKey`) |
| `.with_profiles(ModelProfiles)`, `.with_context_window(alias, n)`, `.with_input_modalities(alias, m)` | what `ModelClient::profile`, `context_window` and `input_modalities` answer (ADR 0063, 0088) |
| `.with_message_batches()` | **opt-in**: serve `Urgency::Bulk` with the Message Batches API as `ModelClient::jobs()` (see *Message Batches* below); off by default, because a batch is kept at Anthropic for 29 days |
| `.with_extra_roots(&ExtraRoots)` | `MODEL_CA_FILE` roots, beside the defaults |
| `PROVIDER`, `DEFAULT_VERSION`, `DEFAULT_MAX_TOKENS` | `"anthropic"`, `"2023-06-01"`, `16384` |
| `AnthropicConfigError` | `= adam_model_http::HttpConfigError` |
