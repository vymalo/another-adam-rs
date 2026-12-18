# adam-mcp: endpoints and uploads

## An endpoint a message announces

`Endpoint::new(url, &SecretString, &McpPolicy)` is one MCP endpoint announced by a **message**, with a bearer known only at run time. It makes one connection per request.

- `list_tools()`, `call_tool(name, args)`, `call_tool_with(name, args, CallOptions)`.
- Results: `RemoteTool` (with the tool's `title` and `meta`), `RemoteResult`, `EndpointError`.

## Signing (adam ADR 0108)

`Endpoint::with_signer(Arc<dyn RequestSigner>)` signs every HTTP request (POST, a stream's GET, a session's DELETE). `Request-Signature` covers the origin as audience, the method, path, query and the SHA-256 of the body. The orchestration layer's thread tools check it beside the token.

- Signing is the deployment's, over the agent's own leaf. With no signer nothing is sent. A signer that fails sends nothing.
- `McpPolicy::thread_tools_signer(signer)` sets it for the thread-tools endpoint alone, never for an `mcp.json` server. `adam-agent` uses the process's own leaf (`adam_service::LeafRequestSigner`).
- Types: `RequestSigner`, `SigningInput`, `SignError`, `CallBearer::signer()`.

Uploads: [their page](uploads.md).
