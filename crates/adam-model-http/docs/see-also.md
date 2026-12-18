# See also

* `src/` unit tests: the SSE parser against a byte-at-a-time oracle (a property test over every split), the caps (line, event, stream), the status table, problem types and `Retry-After`, the body cap, the TLS-failure walk through `io::Error` wrappers, the config error class table (exhaustive), the endpoint id (stable, short, never the URL, a prefix per wire, `openai:` for chat completions as journals hold it). These are the tests that were in `adam-model-openai`'s `errors.rs`, `sse.rs` and `lib.rs`, moved with the code.
* `tests/headers.rs` against a mock server: a key header with its companions and no bearer, the bearer for a bearer provider, two wires on one URL with two endpoint ids, a `429` with `Retry-After` as one request and one classed error.

## See also

[`adam-model`](../../adam-model/README.md),
[`adam-model-openai`](../../adam-model-openai/README.md),
[`adam-model-testkit`](../../adam-model-testkit/README.md).
