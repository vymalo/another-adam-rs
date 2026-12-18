# adam-model-openai: API

| Item | What |
|---|---|
| `OpenAiConfig::new(base_url, api_key)` | plus `timeout`, `extra_headers`. `api_key` is a `SecretString` |
| `OpenAiCompatible::new(config)` | the client. `PROVIDER` is `"openai"` |
| `.with_credentials(DynCredentials)` | headers of every call come from this provider, not `api_key` (ADR 0058) |
| `.with_profiles(ModelProfiles)` | `MODEL_ALIASES_FILE` profiles. `reasoning_effort` goes out by the model's `reasoningWire`. A profile's `contextWindow` beats `with_context_window` (ADR 0088) |
| `.with_max_tokens_field(MaxTokensField)` | `MaxTokens` (default) or `MaxCompletionTokens` |
| `.with_extra_body(map)` | members merged into every request |
| `.with_echo_reasoning(Some(field))` | send reasoning back as `reasoning_content` or `reasoning` |
| `.with_prompt_cache_key(true)` | send `ModelRequest::prompt_cache_key`. Off by default; an extra-body member of that name wins. Support and field name are *unverified* |
| `.with_service_tier(..)`, `.with_tier_budget(..)` | cheaper tier for `Deferred` calls, **off by default** ([tiers](tiers.md)) |
| `.with_batch(BatchOptions)` | OpenAI Batch for `Bulk`, **off until called** ([batch](batch.md)) |
| `.with_context_window(alias, tokens)` | the answer when no profile names a window. Not sent |
| `.with_extra_roots(&ExtraRoots)` | `MODEL_CA_FILE` roots **beside** the defaults, for this endpoint only (ADR 0067). `ExtraRoots::read(path)` or `from_pem(bytes)` |

`OpenAiConfigError` is `adam_model_http::HttpConfigError`, `#[non_exhaustive]`.
