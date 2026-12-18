# Features (2)

| Feature | Default | Effect |
|---|---|---|
| `server` | **yes** | the A2A server (`A2aServer`, `ServerOptions`, `AuthConfig`, the REST binding, Swagger UI, the extended card), card signing (`CardSigner`, `VerifyingKey`, …) and the `push` module; pulls in `axum`, `a2a-server-lf`, `utoipa-swagger-ui`, `reqwest` and `rustls` with `aws-lc-rs`. Without it (ADR 0047, the embedded set) the crate is the `TaskBackend` port, the card's configuration, the extension constants (`REPLACEABLE_ARTIFACT` among them, also re-exported from `push`), `AccessTier`, `Locale`, `ReasoningEfforts`, `ModelChoices`, `AgentModes` and the page types: data, no HTTP, no TLS |
| `client` | no | the generated client of `schema/a2a.cstack` (`rpc::client`), the signing transport (`signed`: `SigningTransport`, `SignerSource`) and the conversion of SDK values (`rpc::convert`); pulls in `cratestack-api`, `adam-leaf`, `adam-cose-stream`, `reqwest` and `http`; needs no server |
| `test-util` | no | ships `InMemoryBackend`, `InMemoryPushStore` and `generate_signing_key_pem` (pulls in `tokio-stream`; the last two need `server`); also useful to other repositories' tests |
