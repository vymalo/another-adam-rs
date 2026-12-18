# adam-model-responses: API

| Item | What |
|---|---|
| `ResponsesConfig::new(base_url, api_key)` | `base_url` with `/v1` (`/responses` is appended). Also `timeout`, `extra_headers` |
| `ResponsesClient::new(config)` | `Debug` shows scheme and host only. `PROVIDER` is `"openai"` |
| `.with_credentials(..)` | headers from this provider, not the key (ADR 0058, 0086) |
| `.with_extra_body(map)` | merged into every request. `model`, `input`, `instructions`, `tools`, `tool_choice`, `stream`, `store`, `include`, `previous_response_id` (and `background`, `background_options`) are refused (`ReservedBodyKey`). `prompt_cache_retention` goes here |
| `.with_prompt_cache_key(bool)` | send `ModelRequest::prompt_cache_key`. Off by default |
| `.with_reasoning_summary(Option<ReasoningSummary>)` | `reasoning.summary`: `auto`, `concise`, `detailed`. Off by default |
| `.with_profiles(..)`, `.with_context_window(..)`, `.with_input_modalities(..)`, `.with_extra_roots(..)` | as on the other wires |
| `.with_batch(BatchOptions)` | OpenAI Batch for `Bulk`, **off until called** ([batch](batch.md)) |
| `.with_mixed_batches(MixOptions)`, `verify_upload` | several runs in one batch, **off until called** ([mixed](mixed.md)) |
| `.with_background_window(..)`, `.with_polling(Polling)` | background mode for `Deferred`, **off until the window is given** ([background](background.md)) |

`ResponsesConfigError` is `HttpConfigError`.
