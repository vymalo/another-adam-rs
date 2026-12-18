# Features

| Feature | Default | Adds |
|---|---|---|
| `mcp` | no | `McpSettings` (brings `adam-mcp` for `McpPolicy`) |
| `export` | no | the `export` module (brings `adam-export`) |
| `pgmq` | no | `ADAM_STORE_WRITE_PATH=queue` (turns on `adam-store-postgres/pgmq`); the shipped binaries and the image do not enable it |

## Who the person is (`PERSON_*`)

`PersonSettings` reads `PERSON_*` ([list](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#who-the-person-is-identityv1-roles-that-serve-a2a)); `serve` builds the gate over `HttpKeys`; `HttpLeases` leases their token.

## The process's own leaf (ADR 0109)
