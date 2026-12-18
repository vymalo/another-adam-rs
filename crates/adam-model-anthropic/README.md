# adam-model-anthropic

An `adam_model::ModelClient` for the **Anthropic Messages API**: `POST {base_url}{path}` (default `{base_url}/messages`), with streaming and tools, **stateless**. The `thinking` blocks of a turn and their signatures are kept and sent back to the model that made them.

The **Messages wire** (ADR 0097, W5) of the [`adam-model`](../adam-model/README.md) port. It owns the request body and the reading of messages and stream events (`src/wire.rs`). HTTP, credentials, the `401` retry, status mapping, SSE and CA roots are in [`adam-model-http`](../adam-model-http/README.md). Siblings: [`adam-model-openai`](../adam-model-openai/README.md), [`adam-model-responses`](../adam-model-responses/README.md).

`MODEL_WIRE=anthropic` builds it in `adam-service` (`MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL_ANTHROPIC_AUTH`, `MODEL_ANTHROPIC_VERSION`). Tool search and `thinking` are not settings there. A host that embeds adam can use it directly.

```rust
let model: DynModel = Arc::new(AnthropicClient::new(AnthropicConfig::new(
    "https://gateway.example.com/anthropic/v1",
    SecretString::from("key"),
))?);
```

- [API](docs/api.md); [messages](docs/wire.md) and [parameters](docs/params.md) on the wire.
- [Cache and binding](docs/cache.md); [what comes back](docs/response.md).
- [Message Batches](docs/batches.md).
- [Errors](docs/errors.md); [facts verified and not](docs/facts.md).

Tests: `cargo nextest run -p adam-model-anthropic` (conformance, wire, batch, and jobs against a mock of the batch endpoints). No key, no network.
