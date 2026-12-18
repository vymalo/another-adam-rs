# adam-service: batch and service tier

Both are off by default (ADR 0098).

- `MODEL_BATCH` (default `false`) becomes `ModelConfig::batch`. `ModelConfig::client` calls
  `ResponsesClient::with_batch`, `OpenAiCompatible::with_batch` or `AnthropicClient::with_message_batches`, so a
  `bulk` call is served by the provider's batch. On `MODEL_WIRE=chat` it is `OpenAiCompatible::with_batch` (D12).
  Mixed batches stay on `responses`.
- `MODEL_SERVICE_TIER` (`flex` or `spot`) becomes `ModelConfig::service_tier`.
- `MODEL_TIER_BUDGET_RETRIES`, `_BACKOFF`, `_MAX_WAIT` become `ModelConfig::tier_budget` (`fall_back` is
  `MODEL_URGENCY_FALLBACK=nearest`). `client` calls `OpenAiCompatible::with_service_tier` and `with_tier_budget`.
- A tier, or a budget without a tier, on a wire other than `chat` is a startup problem.

`ModelConfig` gained the public fields `batch`, `service_tier` and `tier_budget`: a literal needs them.
