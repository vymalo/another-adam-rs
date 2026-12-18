# Test helpers

* `LogCapture::start()`: everything logged on this thread (at every level, so from `rmcp`, `hyper` and `reqwest`
  too) while it lives, as `text()`. Use it in `#[tokio::test]` (a current-thread runtime), where the tasks of the
  test run on the test's thread. One global subscriber is installed once and lines are routed by thread: scoped
  subscribers (`tracing::subscriber::set_default`) miss events when tests share a process, because a callsite
  caches whether anybody listens.
* `wait_until(what, || async { condition })`: polls with a 20 second deadline and fails the test with `what`; the
  tests never sleep for a fixed time and hope.

## Tests

`tests/stdio.rs` (see [`adam-mcp`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#tests)). The rest of the kit is exercised by the tests
that use it: `ThreadToolsServer` by `adam-mcp`'s `tests/endpoint.rs` and `adam-ui`'s `tests/`.
`set_structured_answer(name, body, is_error)` answers a tool with a fixed JSON body (as `structuredContent` and as text), the shape of the real `request_upload`; `adam-mcp`'s `tests/upload.rs` uses it.
