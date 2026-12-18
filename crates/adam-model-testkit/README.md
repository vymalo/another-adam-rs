# adam-model-testkit

The conformance suite for `adam_model::ModelClient` wires: one set of cases every wire (chat completions, Responses,
Messages) passes against a local mock server.

The **testkit** of the model port in [`adam-model`](../adam-model/README.md) (ADR 0097, W0). A wire crate lists it as a
dev-dependency and says what its provider's answers look like. [`adam-model-openai`](../adam-model-openai/README.md),
[`adam-model-responses`](../adam-model-responses/README.md) and
[`adam-model-anthropic`](../adam-model-anthropic/README.md) run it in `tests/conformance.rs`.

No features, database, network or variable. Each case starts its own mock server.

```rust,ignore
struct Chat;
impl adam_model_testkit::WireFixture for Chat { /* client, endpoint_path, completion, stream */ }
fn chat() -> Chat { Chat }
adam_model_testkit::model_client_conformance!(chat);
```

- `model_client_conformance!(make)` generates one `#[tokio::test]` per case. The caller needs `tokio` with `macros` and
  `rt` as a dev-dependency.
- `WireFixture`: `client(base_url) -> DynModel`, `endpoint_path()`, `model()` (default `conformance-model`),
  `completion(&Answer) -> Reply`, `stream(&Answer) -> Reply`.
- `Answer` is closed on purpose, so a new case is an answer every wire must render: `Text`, `ToolCall`, `Refusal`.
- `Reply { status, content_type, body }`, with `Reply::json(&Value)` and `Reply::sse(..)`.
- `cases::*` are the cases as async functions over `&dyn WireFixture`. `serde_json` and `wiremock` are re-exported.


[Wire cases](docs/cases.md) · [Job port](docs/jobs.md)
