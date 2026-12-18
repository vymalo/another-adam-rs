# The check of a call on `/rpc`

The agent serves the A2A procedures on `POST /rpc/{op_id}` (ADR 0108), on the compact signed wire only. With no `verify.enabled` there is no `/rpc`.

| Value | Default | Effect |
|---|---|---|
| `verify.enabled` | `false` | renders `VERIFY_REDIS_URL` and the rest; `/rpc` is served |
| `verify.redisUrlSecret.name`, `.key` | `""` | Secret and key holding `VERIFY_REDIS_URL`; **required**. A URL is never a value |
| `verify.idpKey` | `""` | the identity provider's Ed25519 public key (base64url), `VERIFY_IDP_KEY`; **required** |
| `verify.cluster`, `verify.caFile` | `false`, `""` | `VERIFY_REDIS_CLUSTER`, `VERIFY_REDIS_CA_FILE` |
| `verify.recordsPrefix`, `.replayPrefix` | `""` | binary defaults `edge:` and `agent:<name>:`. The pod's Redis user reads the first and writes only the second |
| `identity.mode` | `""` | `stamp` (binary default) or `envelope` (ADR 0110) |
| `identity.agentNames` | `""` | `IDENTITY_AGENT_NAMES`, comma-separated; empty means the card's name |
| `identity.promptAudience` | `""` | `IDENTITY_PROMPT_AUDIENCE`; **required** with `envelope` |

A `verify` or `identity` value without `verify.enabled` is refused. `config.extraEnv` may not set these variables when it is on.

Back to [the chart](../README.md). Next: [who the person is](person.md).
