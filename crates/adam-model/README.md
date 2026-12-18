# adam-model

The model-client seam: the `ModelClient` trait, its request and response types, and a scripted test double.

It is the **port** for language models. Agents reach models only through `ModelClient`. Implementations: [`adam-model-openai`](../adam-model-openai/README.md) (chat completions), [`adam-model-responses`](../adam-model-responses/README.md), [`adam-model-anthropic`](../adam-model-anthropic/README.md), sharing [`adam-model-http`](../adam-model-http/README.md). [`adam-llm-agent`](../adam-llm-agent/README.md) consumes the trait.

Implementations **never retry**. `Classify::is_retryable` and `retry_after` ([`adam-error`](../adam-error/README.md), re-exported with `ErrorClass`) tell [`adam-runtime`](../adam-runtime/README.md) what to retry. The runtime owns backoff.

- [Requests](docs/requests.md): images, files, urgency, modalities.
- [Providers](docs/providers.md): peak hours and what a provider offers.
- [Jobs](docs/jobs.md) and [extras](docs/job-extras.md): a call that takes minutes to a day.
- [Urgency policy](docs/urgency-policy.md): fields added by ADR 0098.
- [Profiles](docs/profiles.md) and [their refusals](docs/profile-rules.md): per-model settings, `MODEL_ALIASES_FILE`.
- [Refusals](docs/refusals.md): parking a run, and the person's signature.

No features, no environment. Every wire passes `model_client_conformance!` ([`adam-model-testkit`](../adam-model-testkit/README.md)). Older sections: [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model/README.md).
