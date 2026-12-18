# The model gateway (3)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_URGENCY_CEILING` | the laziest urgency a model call may have (ADR 0098, slices D1 and D10; what asks for a lazier urgency is a firing of a schedule, which asks for `deferred` unless its agent folder's `urgency:` says another, and a person's turn is always `interactive`): `interactive` (no waiting anywhere), `deferred` or `bulk` (no ceiling). A call that asks for more waiting runs at the ceiling, and `MODEL_URGENCY_FALLBACK=fail` does not refuse it. Any other word is exit 78 | `bulk` |
| `MODEL_URGENCY_DEFERRED_ORDER` | which a `deferred` model call tries first when the deployment turns on both a service tier (`MODEL_SERVICE_TIER`) and off-peak hours (`MODEL_PEAK_HOURS`) (ADR 0098, slices D7 and D8): `tier-first` (one request on the cheaper tier; the run never parks, so the hours are used only when the tier is not) or `off-peak-first` (a call inside the peak hours parks until they end, then makes an ordinary call). With only one of the two on, the order changes nothing; the other mechanisms keep the client's own order. Any other word is exit 78 | `tier-first` |
