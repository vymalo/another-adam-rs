# The check of a call on `/rpc` (4)

**`IDENTITY_MODE=envelope`**, for direct access. The user is the owner of the key that signed the envelope, which must verify against
a current, not denied `prompt` key of a person, for the audience of `IDENTITY_PROMPT_AUDIENCE`, with `iat` at most 300 s old and 60 s
ahead. The envelope is what the orchestrator signs for the person's AG-UI request: `p = SHA-256(CBOR[agent, content_sha256, msg,
props_sha256, thread])`. The input's `envelope` carries `user`, `binding`, the person's `content` and `forwardedProps` verbatim. The check, in
order: the SHA-256 of the binding is the envelope's `p`; the binding decodes strictly; `content_sha256` is the SHA-256 of the RFC 8785 form of
`content`; `props_sha256` that of `forwardedProps` (`{}` when absent or null); the binding's `thread` is the call's; its `agent` is one of
`IDENTITY_AGENT_NAMES`; then the signature and the record. A call that carries no message (`getTask`, ...) checks the thread and the agent
only. A `caller` that names another person is
refused. A person's own device may sign the call (its record's owner must be the envelope's); a workload of kind `agent` or
`orchestrator` may too.
