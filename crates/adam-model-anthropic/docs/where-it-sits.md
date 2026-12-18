# Where it sits

An **adapter** of the model port in [`adam-model`](../../adam-model/README.md), and the **Messages
wire** of ADR 0097
(slice W5). It owns the request body, the reading of a message and of its stream events
(`src/wire.rs`); the HTTP, the credentials asked for each call, the `401` retry, the status mapping,
the SSE framing and its caps, and the CA roots are [`adam-model-http`](../../adam-model-http/README.md).
The suite every wire passes, `model_client_conformance!` ([`adam-model-testkit`](../../adam-model-testkit/README.md)),
runs over this client in `tests/conformance.rs`. Its siblings are
[`adam-model-openai`](../../adam-model-openai/README.md) (chat completions) and
[`adam-model-responses`](../../adam-model-responses/README.md).

**Selectable in the binaries.** `MODEL_WIRE=anthropic` builds it in `adam-service`
(`MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL_ANTHROPIC_AUTH`, `MODEL_ANTHROPIC_VERSION`); tool search and `thinking`
are not settings there. A host that embeds adam can use it directly. The agent-side notes are in
the evidence page of ADR 0097.
