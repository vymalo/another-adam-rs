# Tests (2)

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
