# Deploy the coder: values for MCP, A2A and hooks

Part of [deploy the coder](../deploy-the-coder.md). The chart README has every value.

| Value | Decision |
|---|---|
| `mcp.websearch.url`, `mcp.context7.enabled` | extra MCP servers, off by default |
| `a2a.push.allowedUrls`, `a2a.cardSigning.secretName` | push-notification webhooks and a signed card, off by default ([chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#push-notifications-and-the-cards-signature-a2a)) |
| `config.hooks.*` | hook programs from a ConfigMap you name, off by default ([chart](../../../deploy/coder/README.md#hook-programs)) |

**Removed** (2026-12-03): `externalSecrets.properties.turnSigningKey`, `turnSigning.*`, `image.signedRepository`, and
any `TURN_*` or `RUN_CERT_*` in `config.extraEnv`. The chart refuses to render with them. The person's signature
rides on every call ([model calls](../../reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-persons-signature)).
