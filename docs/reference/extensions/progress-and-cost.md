# Extensions: progress and cost

Contract links are `https://vymalo.github.io/another-agentic-system/api/<name>`. [Back](../extensions.md).

| Extension | URI | Listed | Served | Contract |
|---|---|---|---|---|
| Steps | `https://agents.vymalo.com/a2a/extensions/steps/v1` | always | yes: a report per step; the [sources](../../../crates/adam-a2a-runtime/docs/sources.md) of a finished answer; the coder's [changed files](../../../crates/adam-coder/docs/files-changed.md) after each push | `steps-v1` |
| Text stream | `https://agents.vymalo.com/a2a/extensions/text-stream/v1` | always | yes: the reply, the model's reasoning, and a [`show` call while it is written](../../../crates/adam-ui/docs/drawing-early.md) (`kind: "a2ui"`) | `text-stream-v1` |
| Usage | `https://agents.vymalo.com/a2a/extensions/usage/v1` | always | yes: a report per model call, totals on the task. Optional members: `urgency` `{asked, mechanism, note?: {served, cause}}` (ADR 0098), `billingId` (the gateway's debit id), `responseId` (the provider's id); each is left out when absent. The card's [`params.sandbox`](../../../crates/adam-a2a/docs/sandbox-declaration.md) says where commands run and their limits | `usage-v1` |
| Resources | `https://agents.vymalo.com/a2a/extensions/resources/v1` | when `A2A_RESOURCES` is on (the default) and `A2A_RESOURCES_BEARER_TOKENS` names a caller; no `params` | yes: the process's pools (`limit`, `inUse`, `waiting`, camelCase keys; `limit: null` is no ceiling) in the metadata of a `working` update at the start of work and at most every 2 s, only to a named caller that activated it; no one else gets a report or an error (ADR 0117) | none yet; a follow-up in the system's repository |
| Build | `https://agents.vymalo.com/a2a/extensions/build/v1` | always | yes: information only | none yet; ADR 0028 |
| Access tier | `https://agents.vymalo.com/a2a/extensions/access-tier/v1` | always, tiers up to `MAX_ACCESS_TIER` (both) | yes: the coder's tools by name, a folder agent's by [what its name says](../../../bin/adam-agent/docs/profiles.md); `adam-engine` reads `Say::with_tier` | `access-tier-v1` |
