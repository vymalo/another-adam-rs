# adam-mcp-testkit

A scriptable MCP server for testing MCP clients over stdio and streamable HTTP. Not published: it panics and exits on purpose. It serves the tests of [`adam-mcp`](../adam-mcp/README.md), [`adam-assembly`](../adam-assembly/README.md) and `adam`.

It is built on the server side of [`rmcp`](https://crates.io/crates/rmcp), so a client meets a real MCP peer, not a mock. Pages: [the tools](docs/tools.md), [the HTTP server](docs/http.md), [the thread-tools fake](docs/thread-tools.md).

## Over stdio

The binary `adam-mcp-test-server` serves `TestServer` on stdin and stdout. In this package's tests, `env!("CARGO_BIN_EXE_adam-mcp-test-server")` is its path (`tests/stdio.rs`). Only the owning package gets that variable.

- `ADAM_MCP_TEST_INSTRUCTIONS`: the text it says on initialize.
- `ADAM_MCP_TEST_PROMPT`: names one prompt it serves.
- It writes `adam-mcp-test-server started, pid N` to stderr. It adds the value of the variable named by `ADAM_MCP_TEST_STDERR_ECHO`. A test can then check that a client keeps an expanded value out of its logs.

## Helpers

- `LogCapture::start()`: everything logged on this thread, at every level, while it lives. Use it in `#[tokio::test]`. One global subscriber routes lines by thread, because scoped subscribers miss events when tests share a process.
- `wait_until(what, || async { condition })`: polls for 20 s, then fails with `what`. Tests never sleep and hope.
