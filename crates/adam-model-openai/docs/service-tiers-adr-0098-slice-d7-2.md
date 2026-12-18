# Service tiers (ADR 0098, slice D7) (2)

| Tier | Word | Provider | What the provider says | Source |
|---|---|---|---|---|
| `ServiceTier::Flex` | `service_tier: "flex"` | DeepInfra | 20% below standard; waits up to 10 minutes for capacity, then runs or answers `429`, **not billed**; a model without flex is served at the standard tier and price | *verified 2026-12-03*, <https://deepinfra.com/blog/flex-service-tier> |
| `ServiceTier::Spot` | `service_tier: "spot"` | Fireworks | 50% of standard; "under high load, requests can return `429` or `503`, so retry or fall back to Standard". Whether the member goes in the body is not stated: *unverified* | *verified 2026-12-03* (the word), <https://docs.fireworks.ai/guides/large-workloads> |
| OpenAI flex | n/a | OpenAI | being wound down; no tier is built for it | *verified 2026-11-29*, <https://developers.openai.com/api/docs/guides/flex-processing> |

Fireworks' flex is a model id and not a parameter, so it is not a `ServiceTier`.
