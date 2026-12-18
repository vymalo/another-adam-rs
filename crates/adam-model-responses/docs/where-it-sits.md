# Where it sits

A request with tools says `parallel_tool_calls: true`, one without says nothing; a `with_extra_body` member of that name wins.

## Where it sits

An **adapter** of the model port in [`adam-model`](../../adam-model/README.md), and the **responses
wire** of ADR 0097
(slice W2). It owns the request body, the reading of a response object and of its stream events
(`src/wire.rs`); the HTTP, the credentials asked for each call, the `401` retry, the status mapping,
the SSE framing and its caps, and the CA roots are [`adam-model-http`](../../adam-model-http/README.md).
The suite every wire passes, `model_client_conformance!` ([`adam-model-testkit`](../../adam-model-testkit/README.md)),
runs over this client in `tests/conformance.rs`. Its sibling for the older protocol is
[`adam-model-openai`](../../adam-model-openai/README.md).

**The default wire of the binaries.** `adam-service`'s `ModelConfig::client` builds this client unless
`MODEL_WIRE=chat` (ADR 0097, slice W6); it is breaking for a gateway that speaks Chat Completions only. A host
that embeds adam can use it directly.
