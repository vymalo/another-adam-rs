# Reasoning level

`Say::with_reasoning_effort` (ADR 0063): a level the run's model does not list is `Invalid`.
[Embedding](../../../docs/how-to/embed-in-an-app.md) says which model, and how a picked model clears it.

## `uploads/v1`

The engine has no HTTP surface, so it lists no agent card and applies no `uploads/v1` itself: the extension (a presigned `PUT` the
orchestrator's thread tools give for a file too large for a message) belongs to a process that serves A2A. A host that embeds the
engine and serves A2A itself lists [`ExtensionConfig::uploads`](../../adam-a2a/src/extensions.rs) (`adam-a2a`) on its card, reads the
folder's `limits.max_inline_upload_bytes` from the definition (`AgentDef::manifest().frontmatter.limits`), and makes the request to the
bucket itself; the engine neither signs nor sends one. `adam-agent` and `adam-coder` do this through `adam-service`
(`UPLOADS_INLINE_MAX_BYTES`, the folder's limit wins).
