# adam-a2a

Serve an adam-rs agent as an A2A (Agent2Agent) server: an `axum::Router` over a small backend
seam (`TaskBackend`), with bearer authentication that fails closed. It holds no task state:
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md) is the durable backend and
[`adam-coder`](../adam-coder/README.md) mounts the result.

JSON-RPC, HTTP+JSON, ProtoJSON and SSE framing are the official SDK's (`a2a-lf`). This crate
implements its `RequestHandler` over `TaskBackend`, because the SDK's default resubscribe works only
inside one process.

| Feature | Default | Compiles in |
|---|---|---|
| `server` | yes | router, agent card, bearer check, push, catalogue |
| `signed` | yes | the agent's own API on `/rpc`, compact signed wire |
| `standard` | yes | JSON-RPC at `/`, HTTP+JSON, Swagger UI |
| `client` | no | the generated `/rpc` client, `SigningTransport`, `CompactTransport` |
| `test-util` | no | `InMemoryBackend`, `InMemoryPushStore` |

`RESOURCES_EXTENSION` and `ExtensionConfig::resources` are the URI and the card entry of `resources/v1` (ADR 0117), served by `adam-a2a-runtime`.

`SandboxDeclaration` is `params.sandbox` of the `usage/v1` card entry: [the sandbox on the card](docs/sandbox-declaration.md).

`A2A_BINDINGS` (read by `adam-service`) picks which bindings are served. The card lists only what
is built and enabled. Without `server` (ADR 0047) the crate is data and the port: no HTTP, no TLS.

More: [the `/rpc` procedures and the catalogue](docs/rpc-and-catalog.md),
[errors](docs/errors.md).

Tests run offline: `cargo test -p adam-a2a`.
