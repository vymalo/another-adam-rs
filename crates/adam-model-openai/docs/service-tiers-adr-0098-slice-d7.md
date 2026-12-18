# Service tiers (ADR 0098, slice D7)

`with_service_tier` makes a `Deferred` call on a cheaper tier: the body carries `service_tier`, and `serves` lists
`Mechanism::Tier` (chat wire, nothing kept at the provider; DeepInfra's flex declares its 10 minute window). An
`Interactive` or `Bulk` call never sends a tier. A `service_tier` member of `with_extra_body` wins over it (it is not a
reserved key, so a deployment that already sets it by hand keeps working).
