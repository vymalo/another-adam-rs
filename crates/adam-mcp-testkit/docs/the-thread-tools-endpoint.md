# The thread-tools endpoint

`ThreadToolsServer` is a fake of the orchestration layer's per-thread tool endpoint
([`thread-tools-v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/thread-tools-v1.md)), in the
shape the real one has: **stateless** streamable HTTP at `/thread-tools/{thread}/mcp` (rmcp's `StreamableHttpService`
over a `NeverSessionManager`, JSON responses, no session id), a bearer check that answers `401` with
`WWW-Authenticate: Bearer error="invalid_token"` for a token that is not on its list (`Bearer` alone for none), and a
tool list computed on every request, so a tool added a moment ago is listed at once. It is how `adam-ui` and the
coder's end-to-end tests meet an agent's thread-tools client.
