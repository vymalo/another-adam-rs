# Extensions: progress and cost

Contract links are `https://vymalo.github.io/another-agentic-system/api/<name>`. [Back](../extensions.md).

| Extension | URI | Listed | Served | Contract |
|---|---|---|---|---|
| Steps | `https://agents.vymalo.com/a2a/extensions/steps/v1` | always | yes | `steps-v1` |
| Text stream | `https://agents.vymalo.com/a2a/extensions/text-stream/v1` | always | yes: the reply and the model's reasoning | `text-stream-v1` |
| Usage | `https://agents.vymalo.com/a2a/extensions/usage/v1` | always | yes: a report per model call, totals on the task. Optional members: `urgency` `{asked, mechanism, note?: {served, cause}}` (ADR 0098), `billingId` (the gateway's debit id), `responseId` (the provider's id); each is left out when absent | `usage-v1` |
| Build | `https://agents.vymalo.com/a2a/extensions/build/v1` | always | yes: information only | none yet; ADR 0028 |
| Access tier | `https://agents.vymalo.com/a2a/extensions/access-tier/v1` | always, tiers up to `MAX_ACCESS_TIER` (both) | yes: the coder's tools by name, a folder agent's by [what its name says](../../../bin/adam-agent/README.md#profiles); `adam-engine` reads `Say::with_tier` | `access-tier-v1` |
