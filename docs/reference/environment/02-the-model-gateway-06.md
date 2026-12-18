# The model gateway (6)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_SERVICE_TIER` | a cheaper service tier that may wait for capacity, for a `deferred` call (ADR 0098, slice D7): `flex` (DeepInfra) or `spot` (Fireworks), sent as `service_tier`. Unset sends none. Only on `MODEL_WIRE=chat`. Any other word, or a tier on another wire, is exit 78 | unset |
| `MODEL_TIER_BUDGET_RETRIES` | with `MODEL_SERVICE_TIER`: how many times a tier call is tried again when the provider answers "no capacity", 0 to 10. A spent budget makes the call again without the tier, dearer, with a note in the usage report, unless `MODEL_URGENCY_FALLBACK=fail`, which ends it with a transient error instead. Without a tier, any of the three budget variables is exit 78 | `2` |
| `MODEL_TIER_BUDGET_BACKOFF` | with `MODEL_SERVICE_TIER`: the wait before the first retry, a time such as `500ms`, `2s` or `1m` (whole seconds without a unit), doubling each retry, 1ms to 5m | `2s` |
| `MODEL_TIER_BUDGET_MAX_WAIT` | with `MODEL_SERVICE_TIER`: the most one wait, and all waits together, may take (a `Retry-After` the provider sent is honoured up to it), 1ms to 10m | `30s` |
