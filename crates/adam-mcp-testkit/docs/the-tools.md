# The tools

Built on the server side of [`rmcp`](https://crates.io/crates/rmcp) 3.5 (features `server`, `transport-io`,
`transport-streamable-http-server`), so a client is tested against a real MCP peer and not a mock of the
client's own idea of one.

## The tools

`TestServer` is the `ServerHandler`. Its tools are made to be asserted on:
