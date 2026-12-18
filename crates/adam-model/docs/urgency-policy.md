# adam-model: urgency policy fields

`UrgencyPolicy` gained public fields (ADR 0098). A struct literal needs them, or `..UrgencyPolicy::default()`.

| Field | Env | Meaning |
|---|---|---|
| `job_max_wait: Option<Duration>` | `MODEL_JOB_MAX_WAIT` | the longest a run waits on one job. `None` uses the mechanism's window. `UrgencyPolicy::job_cap(window)` applies it |
| `deferred_order: DeferredOrder` | `MODEL_URGENCY_DEFERRED_ORDER` | `TierFirst` (default, the order clients declare today) or `OffPeakFirst` |

`resolve` honours `deferred_order` purely. When a level offers both a tier and off-peak hours and retention allows both, the order picks one, whatever order the client declared. With only one of them, or another mechanism first, nothing changes. Tests: `the_deployment_orders_the_tier_and_off_peak_hours` and two more in `urgency.rs`.
