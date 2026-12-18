# MCP, features and uploads

Two features, both off by default; no environment variables.

## `mcp`

An agent whose files name MCP servers runs only when the host allows them:

```rust
let policy = adam_engine::adam_mcp::McpPolicy::default().allow_stdio(true);
let engine = Engine::builder(store, agent, model, "m").secrets(secrets).mcp_policy(policy).start().await?;
```

`mcp_policy` takes the `McpPolicy` that `adam-agent` builds from `MCP_ALLOW_*`. It fails closed: without a policy (or the feature)
`start` refuses such an agent with `EngineError::Invalid`; a kind not allowed, an unset `${VAR}` or a server
that is down is `EngineError::Agent`. Secrets come from `EngineBuilder::secrets`, never files or logs. A
server with `when` loads on demand through `load__group__<server>`. Tests: `tests/mcp.rs`. Off on a phone: it brings TLS.

## `remote`

Turns on `adam-assembly/remote`: `a2a:` subagents through the A2A client, which brings HTTP and TLS and
breaks the embedded tree check. The bearer of `auth: bearer:VAR` comes from `secrets` (missing:
`Error::RemoteAuth`); a plain `http` remote that is not this machine is `Error::RemoteUrl` unless
`allow_insecure_remotes(true)`. Without it, `start` refuses such an agent. Tests: `tests/remote.rs`.

## `uploads/v1`

The engine has no HTTP surface and applies no `uploads/v1`. A host that serves A2A lists
`ExtensionConfig::uploads` on its card, reads `limits.max_inline_upload_bytes` from the definition, and
makes the bucket request itself. `adam-agent` and `adam-coder` do it through `adam-service`
(`UPLOADS_INLINE_MAX_BYTES`).
