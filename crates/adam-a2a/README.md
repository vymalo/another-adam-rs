# adam-a2a

Expose an adam-rs agent as an A2A (Agent2Agent) server: an `axum::Router`
over a small backend seam, with bearer authentication that fails closed.

## Features

| Feature | What it compiles in |
|---|---|
| `server` | the router, the agent card, the bearer check, push, the catalogue (the base of both below) |
| `signed` | the agent's own API on `/rpc`, on the compact signed wire: the check of a signed call, the identity rule, the generated server (`cratestack`, `adam-request-verify`, `adam-cose-stream`) |
| `standard` | the standard A2A bindings (JSON-RPC at `/`, HTTP+JSON) and the Swagger UI that documents them |
| `client` | the generated client of `/rpc`, the signing transport and `compact::CompactTransport`, the SDK client's `Transport` over it (a remote subagent or a delegate swaps its transport and keeps the rest) |

The default has `server`, `signed` and `standard`, so one binary holds both bindings and the configuration picks (`A2A_BINDINGS` in `adam-service`: either, both or none).
The card lists exactly the interfaces the build and the options serve. A binding asked for and not compiled in is not served, and the server says so.

## Where it sits

The **server-side adapter for the A2A protocol**, independent of the agent
runtime. It defines its own port, `TaskBackend`; the durable implementation is
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md), and
[`adam-coder`](../../crates/adam-coder/README.md) mounts the result. This crate holds no
task state. JSON-RPC and HTTP+JSON parsing, ProtoJSON and SSE framing are the official SDK's
(`a2a-lf`, `a2a-server-lf`); this crate implements the SDK's `RequestHandler`
on top of `TaskBackend` instead of using its `DefaultRequestHandler`, whose
resubscribe only works inside one process, and mounts it behind both bindings.

## The procedures on `/rpc` (ADR 0108)

`schema/a2a.cstack` is the A2A methods as CrateStack procedures. With the feature `server` the router also serves
`POST /rpc/procedure.<name>` (`rpc::server`), over the same handler as JSON-RPC and HTTP+JSON, so a call gives the same result on all of
them (`tests/rpc_conformance.rs`). With the feature `client`, `rpc::client` is the generated client, `signed::SigningTransport` signs each call
with the caller's own leaf on the compact signed wire (a single message up to 4 KiB, a stream above) and reads the answer form, and
`rpc::convert` turns `a2a-lf` values into the schema's and back. Every input starts with `caller`, `thread`, `iat`, `envelope` and
`extensions`; the reference is in [the A2A server page](../../docs/reference/a2a-server.md#the-procedures-on-rpc).

`/rpc` takes the compact signed wire only. `ServerOptions::with_signed_rpc` mounts it with an `IdentityPolicy`: a `CallVerifier` (the port; `RequestVerifier` is the implementation over `adam-request-verify`) opens and checks the signed body before the router sees it, and `identity.mode` (`IdentityMode::Stamp` or `Envelope`, ADR 0110) says whose call it is. Without it there is no `/rpc`, and the bearer token is not read there.

## The API catalogue

`catalog` serves `GET` and `HEAD /.well-known/api-catalog` ([ADR 0103](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0103-the-a2a-server-serves-a-public-api-catalogue.md),
[the reference](../../docs/reference/api-catalog.md)). `Catalog::from_section(section, prefix, defaults)` checks a `CatalogSection`
over the `CatalogDefaults` the host derives and writes the answer once. `ServerOptions::with_catalog` mounts it: the path is public
for every method, and the route answers `405` to what it does not serve. A refusal is a `CatalogError` of class `invalid`, naming the key
and never the value.

## Errors

`BackendError` implements `adam_error::Classify` (see
[`adam-error`](../adam-error/README.md)), and converts to one A2A error each.

| Variant | Class | A2A error the client sees |
|---|---|---|
| `TaskNotFound` (also another caller's task) | `NotFound` | `-32001` task not found |
| `NotCancelable` | `Rejected` | `-32002` task not cancelable |
| `UnsupportedOperation` | `Rejected` | `-32004` unsupported operation: a message to a task that has finished (A2A's error for it) |
| `InvalidParams` | `Invalid` | `-32602` invalid params, with the message |
| `Unavailable { message, source }` | `Transient` | `-32603` "backend temporarily unavailable" |
| `Internal { message, source }` | `Internal` | `-32603` "internal error" |

`push::PushStoreError` (`NotFound`, `Conflict`, `Unavailable`, `Internal`; classes `NotFound`, `Conflict`, `Transient`,
`Internal`) is what the push store reports: the handler turns it into `TaskNotFound` or a `BackendError`
(`push_error` in `src/handler.rs`), and the deliverer decides from the class.

The server is the trust boundary: for `Unavailable` and `Internal` the client
gets only the fixed message, and the log gets the whole chain
(`adam_error::report`) under `backend unavailable` or `backend internal
error`. Build them with `BackendError::unavailable(msg)` and
`BackendError::internal(msg)`, then `.with_source(err)`. `is_retryable()` comes
from `Classify` and is true only for `Unavailable`. Malformed request bodies are
answered as described under *Protocol notes*, not through `BackendError`.

## Features

| Feature | Default | Effect |
|---|---|---|
| `server` | **yes** | the A2A server (`A2aServer`, `ServerOptions`, `AuthConfig`, the REST binding, Swagger UI, the extended card), card signing (`CardSigner`, `VerifyingKey`, …) and the `push` module; pulls in `axum`, `a2a-server-lf`, `utoipa-swagger-ui`, `reqwest` and `rustls` with `aws-lc-rs`. Without it ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md), the embedded set) the crate is the `TaskBackend` port, the card's configuration, the extension constants (`REPLACEABLE_ARTIFACT` among them, also re-exported from `push`), `AccessTier`, `Locale`, `ReasoningEfforts`, `ModelChoices`, `AgentModes` and the page types: data, no HTTP, no TLS |
| `client` | no | the generated client of `schema/a2a.cstack` (`rpc::client`), the signing transport (`signed`: `SigningTransport`, `SignerSource`) and the conversion of SDK values (`rpc::convert`); pulls in `cratestack-api`, `adam-leaf`, `adam-cose-stream`, `reqwest` and `http`; needs no server |
| `test-util` | no | ships `InMemoryBackend`, `InMemoryPushStore` and `generate_signing_key_pem` (pulls in `tokio-stream`; the last two need `server`); also useful to other repositories' tests |

No environment variables (the binaries read `A2A_PUSH_*`, `A2A_CARD_SIGNING_*`, `A2A_CATALOG`, `A2A_BINDINGS` and `A2A_DOCS` in
[`adam-service`](../adam-service/README.md) and pass them in `ServerOptions`).

## Tests

`tests/rest.rs` (HTTP+JSON: the card's two interfaces in order; the official client over REST: send, get, list, cancel,
streaming, resubscribe; a task private to its caller on both bindings; errors as status and `ErrorInfo` reason; malformed
requests in the binding's envelope and never before authentication; extensions activated and echoed; push configs
created, read, listed and deleted with secrets write-only; the extended card; an anonymous server), and
`http_json_gives_the_backend_the_same_caller_and_extensions` in `tests/round_trip.rs`. `tests/docs.rs` (the page, its files
and the document are public under the CSP while calls are 401; off, they are closed like any unknown route; the document
validates against the official OpenAPI 3.1 JSON Schema, vendored in `tests/fixtures` (see `third-party-notices.md`), every
`$ref` resolves, operation ids are unique and path parameters declared; every JSON-RPC method the handler dispatches is in
the `oneOf` and the reverse, and each example reaches its method; every REST route is documented and routed and no other
method is served on its paths; the examples and real responses, stream events and errors of both bindings validate against
the document's schemas; the document is the same for every caller and names no token and nothing of the extended card; the
bearer scheme only when bearer is on). `method_tripwire` fails when `Cargo.lock` moves `a2a-server-lf` off 0.4.4: axum
cannot list a router's routes, so `RPC_METHODS` and `REST_ROUTES` mirror the SDK's source and must be re-read then.

`tests/push.rs` (the official client and a local webhook: off by default and card flags, create/get/list/delete, secrets write-only,
another caller refused, disallowed URLs refused, each state change delivered in order with the token and the credentials,
a config in `SendMessage`, retry after 500s, **delivery resumes after a restart on the same store without loss**, give-up
after the bound, a redirect never followed, a private address refused at delivery), `tests/list_tasks.rs` (order, pages by
cursor, filters, isolation, bad and foreign tokens), `tests/card.rs` (the extended card needs authentication and shows the
extra entries; the signature verifies with the key set and fails when the card is altered; the extended card is signed too),
`src/signing.rs`'s `the_turn_keys_of_adam_core_sign_as_aws_lc_rs_does` (the turn signature of `adam-core`, pure Rust, gives
the bytes `aws-lc-rs` gives for the same PKCS#8 key)
and `tests/round_trip.rs`: a real A2A client (`a2a-client-lf`) against the router
over TCP, using `InMemoryBackend` (card, send, streaming, get, cancel,
resubscribe, `input-required` follow-ups, a message to a finished task as `-32004`, error mapping, malformed bodies
(`malformed_json_with_a_valid_token_is_rejected_cleanly`,
`wrong_content_type_is_rejected_cleanly`,
`an_oversized_body_is_an_invalid_request`), authentication on every route,
keepalive frames, caller isolation). Unit tests in `src/backend.rs`
(`class_table`, `the_source_is_kept_and_not_repeated_in_the_message`,
`a2a_errors_do_not_leak_the_cause`, the extension entries of `src/extensions.rs`, `steer/v1` included, `locale/v1`'s card entry and its reading (`src/locale.rs`), `reasoning/v1`'s entry and its reading (`src/reasoning.rs`), `model-pick/v1`'s entry and its reading (`src/model_pick.rs`: the choices with their `efforts`, the named default `params.defaultModel` and `params.defaultEfforts`, the default never a pick), `file-refs/v1`'s entry and the card's `defaultInputModes` with it (`FILE_INPUT_TYPES`, `src/card.rs`), `prompt-statement/v1`'s entry and its reading (`src/prompt_statement.rs`: activation, an absent envelope, every malformed entry refused without its value), the send paths and
the legacy push config of `src/rest.rs`, and which paths are public in `src/docs.rs` and `src/auth.rs`). The crate's own
dev-dependency turns on `test-util`. Offline, no environment variables.

`tests/catalog.rs` (ADR 0103): the catalogue's document, `Content-Type` with the profile, `Link`, `HEAD`, `304`, `405`, each refusal, and no credential needed beside a closed A2A endpoint.

## See also

[`adam-a2a-runtime`](../adam-a2a-runtime/README.md),
[`adam-coder`](../../crates/adam-coder/README.md),
[`adam-error`](../adam-error/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a/README.md#api-at-a-glance)
- [Routes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a/README.md#routes)

`tests/compact_transport.rs` (ADR 0108, ADR 0110): `CompactTransport` over the signed `/rpc`, for the caller the stamp names. A data part (the answer to a question set, `application/vnd.vymalo.questions-answer+json`) reaches the backend whole, with its media type: the compact wire carries a message's parts as A2A JSON.
