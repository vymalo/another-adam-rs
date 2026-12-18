# API at a glance (2)

| Item | What |
|---|---|
| `ResponsesConfig` | `base_url` (with `/v1`; `/responses` is appended), `api_key: SecretString`, `timeout`, `extra_headers`; `ResponsesConfig::new(base_url, api_key)` |
| `ResponsesClient::new(config)` | the client; `Debug` shows the gateway by scheme and host only and never a key or a header value |
| `.with_credentials(DynCredentials)` | the headers of every call come from this provider instead of the key (ADR 0058); request signing (ADR 0086) is one |
| `.with_extra_body(map)` | members merged into every request; `model`, `input`, `instructions`, `tools`, `tool_choice`, `stream`, `store`, `include` and `previous_response_id` are refused (`ReservedBodyKey`). `prompt_cache_retention` goes here |
| `.with_prompt_cache_key(bool)` | send `ModelRequest::prompt_cache_key` as `prompt_cache_key`; off by default (slice W7 decides from a measurement) |
| `.with_reasoning_summary(Option<ReasoningSummary>)` | ask for `reasoning.summary` (`auto`, `concise`, `detailed`): what a person reads of the reasoning; off by default |
| `.with_profiles(ModelProfiles)`, `.with_context_window(alias, n)`, `.with_input_modalities(alias, m)` | what `ModelClient::profile`, `context_window` and `input_modalities` answer (ADR 0063, 0088) |
