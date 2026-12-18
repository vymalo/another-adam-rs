# adam-model-openai: service tiers

ADR 0098, slice D7. `with_service_tier` makes a `Deferred` call on a cheaper tier. The body carries `service_tier`, and `serves` lists `Mechanism::Tier` (chat wire, nothing kept at the provider). `Interactive` and `Bulk` calls never send a tier. A `service_tier` member of `with_extra_body` wins. No deployment setting turns it on yet.

| Tier | Provider | What the provider says |
|---|---|---|
| `Flex` | DeepInfra | 20% below standard. Waits up to 10 minutes for capacity, then runs or answers `429`, **not billed**. A model without flex runs at standard price. *Verified 2026-12-03*, <https://deepinfra.com/blog/flex-service-tier> |
| `Spot` | Fireworks | 50% of standard. "Under high load, requests can return `429` or `503`." The word is *verified 2026-12-03* (<https://docs.fireworks.ai/guides/large-workloads>). That it goes in the body is *unverified* |

OpenAI flex is being wound down: no tier is built for it (*verified 2026-11-29*). Fireworks' flex is a model id, not a parameter.

No capacity and the retry loop: [no capacity](no-capacity.md).
