# Where it sits (2)

* `model_client_conformance!(make)` generates one `#[tokio::test]` per case. `make` is a path to a
  `fn() -> impl WireFixture`; the calling crate needs `tokio` with `macros` and `rt` as a
  dev-dependency.
* `WireFixture`: `client(base_url) -> DynModel` (the wire's client with a key, for the mock server's
  base URL), `endpoint_path()` (`/chat/completions`), `model()` (the alias the cases name, default
  `conformance-model`), `completion(&Answer) -> Reply` and `stream(&Answer) -> Reply` (the provider's
  answer in this dialect).
* `Answer`: what the provider answers, closed on purpose so a case added is an answer every wire must
  render: `Text { text, chunks, usage }`, `ToolCall { id, name, arguments, usage }`,
  `Refusal { text, usage }`.
* `Reply { status, content_type, body }`, `Reply::json(&Value)`, `Reply::sse(&[(Option<&str>, String)])`
  (an optional `event:` name, for the wires that have them).
* `cases::*`: the cases as plain async functions taking `&dyn WireFixture`.
* Re-exports: `serde_json` and `wiremock`, so a fixture needs no second version of either.
