# adam-model-http

What the model wires of adam-rs share: the HTTP client of one endpoint, the credentials asked for
each call, the status-to-error mapping and the SSE framing. A wire crate owns its request body and
its events; it owns no HTTP.

## Where it sits

Below the **wires** of the model port in [`adam-model`](../adam-model/README.md)
([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md),
slice W0): [`adam-model-openai`](../adam-model-openai/README.md) (chat completions) today, and the
Responses and Messages wires after it. It was `adam-model-openai`'s HTTP; moving it out changed no
behaviour. It depends on `adam-model` only (the types, `ModelCredentials`, `ModelError`), never on
a wire, and a host that talks one wire links this crate once.

```mermaid
flowchart LR
    wire["a wire crate<br/>(body, events)"] --> http["adam-model-http"]
    http --> model["adam-model<br/>(ModelCredentials, ModelError)"]
    http --> reqwest["reqwest + rustls"]
```

## API at a glance

| Item | What |
|---|---|
| `HttpEndpoint::new(&Settings, DynCredentials)` | the client of one endpoint: validates the base URL and the extra headers, builds the HTTP client (no redirect, default headers, a user agent, `connect_timeout`), no network call. `Settings { base_url, path, endpoint_prefix, user_agent, timeout, extra_headers }` |
| `HttpEndpoint::post(Post)` | one call: asks the provider for headers, sends the **exact bytes** of `Post::body`, retries once after a `401` the provider asks to retry (`ModelCredentials::rejected`), and maps a status of 400 or above: a `402` the provider parks is `Refused { over_limit }`, the slug `model_locked` is `ModelLocked`, a park is `Refused` (status, slug and wait only, never a body or a header), anything else is `from_http`. `Post { body, streaming, model, run, prompt_statement, headers }` |
| `HttpEndpoint::post_tier(Post)` | `post` for a call on a cheaper service tier (ADR 0098 D7): an answer of no capacity (`503`, or `429` whose body says `capacity`, `errors::no_capacity`; never one with a gateway problem type) is `ModelError::NoCapacity`, class `Transient`; every other status maps as in `post` |
| `HttpEndpoint::request_at(Method, path, content_type, Post)` | `request` for another resource of the same API: `path` follows the **base URL** (`/files`, `/batches/batch_1/cancel`, not the endpoint's own path) and the body is sent as `content_type` (a multipart upload), with the same credentials (the provider sees this method, this URL and these exact bytes), signing, `401` retry and status mapping. Added for OpenAI Batch (ADR 0098 D4) |
| `adam_model_http::batch` | the wire-independent half of a provider batch (ADR 0098 D12): the multipart upload, create, state mapping, line pick by `custom_id`, cancel, the caps. Used by `adam-model-responses` and `adam-model-openai` |
| `HttpEndpoint::signature_headers_at(Method, target, Post)` | the person's headers (`Prompt-User-Signature`, `Prompt-Binding`) the credential provider would add to a call that is **not sent**, for `target` on the base URL's origin: a run's proof of a line that travels in a file (a mixed batch, ADR 0098 D11). Never returns a token; an empty list is a provider with no pair for the run |
| `HttpEndpoint::request(Method, suffix, Post)` | `post` for another call on the same endpoint: `Method::Get` or `Post` on the URL plus `suffix` (`/resp_1`, `/resp_1/cancel`, `/resp_1?stream=true&starting_after=7`), with the same credentials, signing, `401` retry and status mapping; a `Get` sends no body. The caller checks any id it puts in `suffix` |
| `HttpEndpoint::{url, endpoint, timeout, with_credentials, with_extra_roots}` | the URL as sent (and signed), the stable endpoint id, the provider that replaces the first one, the CA roots trusted beside the defaults |
| `endpoint_id(prefix, base)`, `endpoint_for_logs(url)` | the id of an endpoint is `{prefix}:` and 16 hex digits of the SHA-256 of the base URL. **Each wire passes a prefix of its own** (`openai` for chat completions, which journals already hold), so two wires on one URL never share a `ProviderTurn` binding; `endpoint_for_logs` is the scheme, host and port only |
| `HttpConfigError`, `ExtraRoots`, `MAX_CA_FILE_BYTES` | a configuration the endpoint cannot be built from, including `UnsupportedWire` (a `MODEL_WIRE` no client is built for; the enum is `#[non_exhaustive]`) (class `Invalid`, the HTTP client `Internal`), and the PEM roots of `MODEL_CA_FILE` (checked with the TLS backend; a file over 1 MiB is refused unread) |
| `read_body`, `BoundedBody`, `MAX_BODY_BYTES`, `transport_error` | a body read under the 16 MiB cap, and a transport failure as its class (a timeout, a failed TLS handshake and an unreachable endpoint are three different errors) |
| `sse::{SseParser, Limits, deltas}`, `SseDecoder` | server-sent events under the caps (a line 1 MiB, an event 4 MiB, a stream 64 MiB, each a `Protocol` error before the buffer grows past it) and the driver that turns a body into `ModelDelta`s through the wire's `SseDecoder` (`push`, `push_last`, `remaining`, `finish`, and `DONE`, the payload that ends the stream when the protocol has one: `[DONE]` of chat completions, none for the others). The stream ends with one `Finished` or one `Err`; the idle timeout is `Transient` |
| `errors::{from_http, from_error_object, problem_type, refusal_code, parse_retry_after}` | the status table (`401`/`403` `Auth`, `429` `ModelBusy` with the wait from `Retry-After` as seconds or an HTTP date, else `RateLimit-Reset` (seconds), else the `reset=` of the `RateLimit` field (`errors::busy_wait`; no header, no wait: `retry_after: None`), `408` and `5xx` `Transient`, a context-length `400`/`413`/`422` `ContextLength`, other `4xx` `InvalidRequest`), the slug of a refusal (`refusal_code` reads, in this order: the `Error-Code` header, which the stream form of a refusal carries beside its error item `[5, {class, retryable, message}]`; `details.error_code`, else `code`, of the error item of a signed-wire answer (`application/vnd.another.cose+cbor-seq`, item 0 then `{code, message, details: {error_code}}`); an RFC 9457 `type`'s last path segment from `application/problem+json`; `error.code` or `error.details.error_code` from an OpenAI- or Anthropic-shaped body), and an error object inside a 200 or a stream (the model's, never a gateway refusal, never a park) |

## The credential header is the provider's

The endpoint sends whatever headers `ModelCredentials::headers` gives, as sensitive values. Chat
completions use `StaticBearer` (`Authorization: Bearer`); a wire that reads another header gives
`adam_model::StaticKeyHeader::new("x-api-key", key).with_header("anthropic-version", "2023-06-01")`.
A provider may not set the headers that frame the request (`content-type`, `content-length`,
`accept`, `host`, `transfer-encoding`), and `extra_headers` may not name `authorization` or
`proxy-authorization`. The person's signature is a provider too (`adam_model::InjectedRun`): it sends the pair of the call's `prompt_statement`
byte for byte, so a new path or body needs no change here. adam signs no call (the owner's decision of 2026-12-03).

No retries, no backoff: failures are returned classed, and the runtime decides.

## Features and environment

`aws-lc` (default): the TLS provider reqwest and rustls link; a host that installs its own builds
with `default-features = false`. The crate reads no environment variable.

## Tests

* **Unusable model output.** An answer that says the tool-call arguments are not valid JSON (llama.cpp's "Failed to parse tool call arguments as JSON", or the gateway's code `model_output_invalid`) is `ModelError::OutputInvalid`, class `Rejected`: the run does not send the same request again, and the error keeps none of the upstream text. Any other upstream message in an error is cut to 160 characters (`errors::MAX_DETAIL`); a run records at most 300 characters of an error (`adam_runtime::MAX_ERROR_CHARS`), and keeps an agent's own failure, such as the coder's failing checks with their findings, whole up to 32,768 characters (`adam_runtime::MAX_VERDICT_CHARS`).
* `tests/refusal_forms.rs`: each form of a refusal (the stream's `Error-Code` header, the signed wire's `details.error_code`) parks the run as the old problem type did, with the status and `Retry-After` unchanged; `errors.rs` unit tests read both forms and the old JSON ones.
* `src/` unit tests: the SSE parser against a byte-at-a-time oracle (a property test over every split), the caps (line, event, stream), the status table, problem types and `Retry-After`, the body cap, the TLS-failure walk through `io::Error` wrappers, the config error class table (exhaustive), the endpoint id (stable, short, never the URL, a prefix per wire, `openai:` for chat completions as journals hold it). These are the tests that were in `adam-model-openai`'s `errors.rs`, `sse.rs` and `lib.rs`, moved with the code.
* `tests/headers.rs` against a mock server: a key header with its companions and no bearer, the bearer for a bearer provider, two wires on one URL with two endpoint ids, a `429` with `Retry-After` as one request and one classed error.

## See also

[`adam-model`](../adam-model/README.md),
[`adam-model-openai`](../adam-model-openai/README.md),
[`adam-model-testkit`](../adam-model-testkit/README.md).
