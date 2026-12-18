# The check of a call on `/rpc` (2)

| Variable | What it does | Default |
|---|---|---|
| `VERIFY_IDP_KEY` | the Ed25519 public key that seals the records, 32 bytes in base64url. Up to four, comma-separated, the first the current one, while the identity provider rotates. Required with `VERIFY_REDIS_URL` | unset (required) |
| `IDENTITY_MODE` | `stamp` or `envelope`: who the user of a call is, below. Any other word is exit 78 | `stamp` |
| `IDENTITY_AGENT_NAMES` | the names an envelope's binding may carry as its `agent`: the id the orchestrator knows this agent by. Comma-separated | the agent's card name |
| `IDENTITY_PROMPT_AUDIENCE` | the origin a person's envelope names (the API origin their device signed for), such as `https://api.example.com`. Required with `IDENTITY_MODE=envelope`; without it, a call of an in-house agent is refused | unset |

The check is the edge's and the model gateway's (`adam-request-verify`): size, strict decode, the time window, the sealed record
and the deny lists in one round trip, the signature, and only then the replay claim and the key's rate limit. A call that is not
signed, is signed by an unknown or denied key, is old or is a replay is answered `401` before the router sees it (`415` for another
wire, `413` too large, `429` over a limit, `503` while the store does not answer), so no task exists. The answer is in the answer
form: an unsigned item 0 that says what the service sent, then the service's items.
