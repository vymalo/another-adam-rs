# adam-model-responses

An `adam_model::ModelClient` for the OpenAI **Responses API**: `POST {base_url}/responses`, with streaming and function tools, **chained** (`store: true`, `previous_response_id`). The encrypted reasoning of a turn is kept and sent back to the model that made it. A request with tools says `parallel_tool_calls: true` (a `with_extra_body` member of that name wins).

It is the **responses wire** of ADR 0097 (slice W2) over the [`adam-model`](../adam-model/README.md) port. It owns the request body and the reading of responses and stream events (`src/wire.rs`). HTTP, credentials, the `401` retry, status mapping, SSE and CA roots are in [`adam-model-http`](../adam-model-http/README.md). Its sibling for the older protocol is [`adam-model-openai`](../adam-model-openai/README.md).

**The default wire of the binaries.** `adam-service`'s `ModelConfig::client` builds it unless `MODEL_WIRE=chat` (slice W6). That is breaking for a gateway that speaks Chat Completions only.

```rust
let model: DynModel = Arc::new(ResponsesClient::new(ResponsesConfig::new(
    "https://gateway.example.com/v1",
    SecretString::from("sk-..."),
))?);
```

- [API](docs/api.md) and the request on the wire ([messages](docs/wire.md), [tools](docs/wire-tools.md)).
- [Chained conversations](docs/chain.md) and [what comes back](docs/response.md).
- [Background mode](docs/background.md) ([jobs](docs/background-jobs.md)), [batch](docs/batch.md), [mixed batches](docs/mixed.md).
- [Facts and tests](docs/facts.md).
