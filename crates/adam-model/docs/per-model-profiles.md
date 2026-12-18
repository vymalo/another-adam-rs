# Per-model profiles

ADR 0098 (deferred order): `UrgencyPolicy` gains the public field `deferred_order: DeferredOrder` (`MODEL_URGENCY_DEFERRED_ORDER`; `TierFirst`, the default, is the order the clients declare today, `OffPeakFirst` puts `Mechanism::OffPeak` before `Mechanism::Tier`). `resolve` honours it, purely: when a level offers both and the retention policy allows both, the one the order names first is chosen, whichever order the client declared them in; with only one of them, or any other mechanism first in the client's order, nothing changes. A struct literal of the policy needs `deferred_order: DeferredOrder::default()` or `..UrgencyPolicy::default()`. Tests: `the_deployment_orders_the_tier_and_off_peak_hours` and two more in `urgency.rs`.

The suite every adapter passes is `model_jobs_conformance!` in [`adam-model-testkit`](../../adam-model-testkit/README.md).

## Per-model profiles
