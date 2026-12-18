# adam-model-http

What the model wires share: the HTTP client of one endpoint, credentials asked per call, status-to-error mapping and SSE framing. A wire crate owns its request body and events, and **no HTTP**.

It sits below the wires of the [`adam-model`](../adam-model/README.md) port (ADR 0097, W0): [`adam-model-openai`](../adam-model-openai/README.md), [`adam-model-responses`](../adam-model-responses/README.md), [`adam-model-anthropic`](../adam-model-anthropic/README.md).

- [The endpoint](docs/endpoint.md), [other calls](docs/calls.md), [errors](docs/errors.md), [bodies and SSE](docs/sse.md).

## The credential header is the provider's

The endpoint sends the headers `ModelCredentials::headers` gives, as sensitive values. Chat completions use `StaticBearer`. Another header: `StaticKeyHeader::new("x-api-key", key).with_header("anthropic-version", "2023-06-01")`.

A provider may not set framing headers (`content-type`, `content-length`, `accept`, `host`, `transfer-encoding`). `extra_headers` may not name `authorization` or `proxy-authorization`. The person's signature is a provider too (`InjectedRun`): it sends the call's `prompt_statement` unchanged. adam signs no call (owner, 2026-12-03).

**No retries, no backoff.** Failures come back classed and the runtime decides.

## Features and tests

`aws-lc` (default) is the TLS provider. A host with its own uses `default-features = false`. No environment variable.

Tests: `tests/headers.rs`, `tests/refusal_forms.rs`, and unit tests (the SSE parser against a byte-at-a-time oracle).
