# Environment variables: the check of a call on `/rpc`

One part of the [environment variables](../environment.md) reference.

### The check of a call on `/rpc`, and who the user is

`POST /rpc/{op_id}` serves the procedures of `crates/adam-a2a/schema/a2a.cstack` (ADR 0108) on the compact signed wire only. The
signature replaces the bearer token, which `/rpc` does not read. The settings are shared by both profiles and read by every role
that serves A2A. With no `VERIFY_REDIS_URL` there is no `/rpc`; a setting of this section without it is exit 78.

| Variable | What it does | Default |
|---|---|---|
| `VERIFY_REDIS_URL` | the identity provider's Redis, `redis://` or `rediss://`: the sealed records of the keys and the deny lists are read from it, and this process's replay claims and counters are written to it. A secret reference in the chart | unset: no `/rpc` |
| `VERIFY_REDIS_CLUSTER` | the URL is a seed node of a Redis cluster | `false` |
| `VERIFY_REDIS_CA_FILE` | the PEM CA of a `rediss://` server under a private CA. It must be an existing file | unset |
| `VERIFY_RECORDS_PREFIX` | where the identity provider writes its records and deny lists; the same prefix the edge reads | `edge:` |
| `VERIFY_REPLAY_PREFIX` | where this process writes its replay claims and rate counters, so its Redis user writes only there. It must not be `VERIFY_RECORDS_PREFIX` | `agent:<name>:` (the agent's name) |
| `VERIFY_IDP_KEY` | the Ed25519 public key that seals the records, 32 bytes in base64url. Up to four, comma-separated, the first the current one, while the identity provider rotates. Required with `VERIFY_REDIS_URL` | unset (required) |
| `IDENTITY_MODE` | `stamp` or `envelope`: who the user of a call is, below. Any other word is exit 78 | `stamp` |
| `IDENTITY_AGENT_NAMES` | the names an envelope's binding may carry as its `agent`: the id the orchestrator knows this agent by. Comma-separated | the agent's card name |
| `IDENTITY_PROMPT_AUDIENCE` | the origin a person's envelope names (the API origin their device signed for), such as `https://api.example.com`. Required with `IDENTITY_MODE=envelope`; without it, a call of an in-house agent is refused | unset |

The check is the edge's and the model gateway's (`adam-request-verify`): size, strict decode, the time window, the sealed record
and the deny lists in one round trip, the signature, and only then the replay claim and the key's rate limit. A call that is not
signed, is signed by an unknown or denied key, is old or is a replay is answered `401` before the router sees it (`415` for another
wire, `413` too large, `429` over a limit, `503` while the store does not answer), so no task exists. The answer is in the answer
form: an unsigned item 0 that says what the service sent, then the service's items.

**`IDENTITY_MODE=stamp`** (ADR 0110). The agent accepts a call signed by a leaf whose record has kind `orchestrator`, whose input
carries `caller` (`sub`, `device`, `kind`) and `thread`, with `iat` at most 300 s old and 60 s ahead. The user is `caller.sub`: it
scopes tasks, memory and approvals. The person's envelope travels on to the model gateway unread.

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

**Only the orchestrator stamps.** A call signed by kind `agent` never carries a user of its own: it is checked as in `envelope`
mode, whatever the setting. A signer of any other kind is refused in `stamp` mode. Every refusal happens before a task exists; an
envelope that is old is `prompt_expired` and one that is not valid `prompt_signature_invalid`, as the gateway says them.
