# Jobs (ADR 0098, slice D3) (4)

`Usage::billing_id` is the gateway debit id (`Usage` is not `Copy`). [`ModelBusy`](../../../docs/reference/model-busy.md).

ADR 0098 D7 (flex and spot tiers): `ModelError::NoCapacity { retry_after }`, `Downgrade::NoCapacity` and `UrgencyNote::log()` are new. A service tier (flex, spot) had no capacity: class `Transient` (retryable), **never billed** and never carrying usage. The client that made a tier call retries it within its budget and makes it again without the tier; the note says `cause: no_capacity` (`served: interactive`, `mechanism: stream`) and `UrgencyNote::log` writes the `warn` line of target `adam_model::urgency` (`Resolution::log` writes it through the same function). `ModelError` is `#[non_exhaustive]`; **`Downgrade` is closed**, so a host that matches it without `_` gains a compile error and must add the arm

ADR 0098 (job cap): `UrgencyPolicy` gains the public field `job_max_wait: Option<Duration>` (`MODEL_JOB_MAX_WAIT`; `None` is the mechanism's window) and `UrgencyPolicy::job_cap(window)`; a struct literal of the policy needs `job_max_wait: None` or `..UrgencyPolicy::default()`.
