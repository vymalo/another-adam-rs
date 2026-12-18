# Over HTTP

The binary `adam-mcp-test-server` serves `TestServer` on stdin and stdout; `env!("CARGO_BIN_EXE_adam-mcp-test-server")`
is its path in the tests of this package (`tests/stdio.rs`, which tests `adam-mcp` against a child process; the
stdio tests live here because only the owning package gets that variable); `ADAM_MCP_TEST_INSTRUCTIONS` is the text it says when it initializes and `ADAM_MCP_TEST_PROMPT` names one prompt it serves. It writes `adam-mcp-test-server
started, pid N` to stderr, and, when `ADAM_MCP_TEST_STDERR_ECHO` names an environment variable, that variable's
value too, so a test can check that a client keeps a value it expanded out of its logs.

## Over HTTP
