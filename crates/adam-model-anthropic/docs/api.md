# adam-model-anthropic: API

| Item | What |
|---|---|
| `AnthropicConfig::new(base_url, api_key)` | `base_url` with its version prefix (`https://api.anthropic.com/v1`, or a gateway's `.../anthropic/v1`). Also `path`, `auth`, `version` (`2023-06-01`), `timeout`, `extra_headers` |
| `AuthStyle` | `ApiKey` (`x-api-key`) or `Bearer` |
| `AnthropicClient::new(config)` | `Debug` shows scheme and host only |
| `.with_credentials(..)` | headers come from this provider (ADR 0058), request signing included (ADR 0086) |
| `.with_prompt_cache(Option<CacheTtl>)` | `cache_control` breakpoints: `FiveMinutes` (default) or `OneHour`. `None` writes none |
| `.with_tool_search(Option<ToolSearch>)` | a `Regex` or `Bm25` search tool; defers the tools a run was given after its first call. Off by default |
| `.with_thinking(Option<Thinking>)` | always send `Adaptive(display)`, `Enabled { budget_tokens }` or `Disabled`. Absent by default |
| `.with_default_max_tokens(n)` | for a request with no cap (required by the API): 16384 |
| `.with_extra_body(map)` | merged into every request. `model`, `max_tokens`, `system`, `messages`, `tools`, `tool_choice`, `stream` are refused (`ReservedBodyKey`) |
| `.with_profiles(..)`, `.with_context_window(..)`, `.with_input_modalities(..)` | what `profile`, `context_window`, `input_modalities` answer |
| `.with_message_batches()` | **opt-in**: `Urgency::Bulk` as `jobs()`. Batches stay at Anthropic 29 days |
| `.with_extra_roots(..)` | `MODEL_CA_FILE` roots |

`PROVIDER` is `"anthropic"`. `AnthropicConfigError` is `HttpConfigError`.
