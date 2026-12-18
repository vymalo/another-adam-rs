# Who the user is

The signature says who sent a call: a sealed identity-provider record with a kind (`orchestrator`, `agent`, `phone`,
`desktop`, `web`). `identity.mode` (`IDENTITY_MODE`, ADR 0110) says for whom the call is. The user scopes tasks, memory and
approvals and replaces `token-<index>` on `/rpc`. Refusals come before a task exists.

| | `stamp` (default) | `envelope` |
|---|---|---|
| Signed by | kind `orchestrator` | an in-house workload (`orchestrator`, `agent`) or the person's own device (`phone`, `desktop`, `web`; its owner must be the envelope's) |
| Reads | `caller.sub`, `thread`, `iat` (at most 300 s old, 60 s ahead) | the `envelope`: a current, not denied `prompt` key; binding hashes equal the hashes of `content` and `forwardedProps`; same `iat` rule |
| User | `caller.sub` | the owner of the envelope's key; a `caller.sub` naming another person is refused |
| Envelope | goes to the model gateway unread | goes to the gateway unchanged |

A call signed by kind `agent` is checked as `envelope` in any mode, because only the orchestrator stamps. The
orchestrator sends, in `stamp` mode, its own leaf signature, `caller` (the edge's stamp), `thread`, a fresh `iat` and the
person's `envelope`. In `envelope` mode it sends the same, with `caller.sub` empty or the same person.

The binding of an envelope is `[agent, content_sha256, msg, props_sha256, thread]`. The input's `envelope` carries
`content` and `forwardedProps` so the agent can recompute it. Order of checks:
[environment page](../environment/04-the-check-of-a-call-on-rpc.md).
