# Service tiers (ADR 0098, slice D7) (4)

**The retry loop is inside the client** (`complete` and the start of `stream`), not in the run: it needs the body of
the answer, it must not spend a run's retry or its park (ADR 0067) on a provider blip, and nothing of it is journaled
because nothing was billed. `TierBudget { retries: 2, backoff: 2 s (doubling), max_wait: 30 s, fall_back: true }` is
the default: the first attempt, two retries, never more than 30 s of waiting in all, a `Retry-After` honoured up to
that cap. When it is spent the call is made again **without the tier**: a `warn` line of target `adam_model::urgency`
(`asked=deferred served=interactive mechanism=stream cause="no_capacity"`) and the same note on the response's usage
(`UrgencyNote`, `Downgrade::NoCapacity`). With `fall_back: false` (for a deployment that refuses a dearer call than it
asked for) the call ends with `NoCapacity` instead.

**Billing.** An answer of no capacity is an error: it has no response, so no tokens and no cost reach the usage a
call reports; only the attempt that ran does (`tests/tier.rs`, whose `429` body holds a usage that must never appear).

Tests: `tests/tier.rs` (wiremock). No deployment setting turns the tier on yet: a host calls `with_service_tier`.
