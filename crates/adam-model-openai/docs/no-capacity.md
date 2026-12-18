# adam-model-openai: no capacity

`ModelError::NoCapacity` (`Transient`) is told from a rate limit by status and body, only on a tier call. It is a `503`, or a `429` whose body contains `capacity` (any case). Neither provider documents those bodies (*unverified*). Any other `429` stays `RateLimited`. A gateway problem type is the gateway's refusal, never no capacity.

The retry loop is **inside the client**. It needs the body, and must not spend a run's retry or park (ADR 0067) on a provider blip. Nothing is journaled because nothing was billed. Default `TierBudget { retries: 2, backoff: 2 s doubling, max_wait: 30 s, fall_back: true }`.

When it is spent the call is made again **without the tier**: a `warn` line (`asked=deferred served=interactive mechanism=stream cause="no_capacity"`) and the same `UrgencyNote` on the usage. With `fall_back: false` the call ends with `NoCapacity`. A no-capacity answer is an error with no response, so no tokens or cost reach the usage (`tests/tier.rs`).
