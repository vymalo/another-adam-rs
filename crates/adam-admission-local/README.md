# adam-admission-local

The in-process `Admission` of adam-rs (ADR 0065, decision 3): one ceiling, held by one process. A
`tokio::sync::Semaphore` per pool and per conversation, and one token bucket for a model's tokens per minute.

- One semaphore per pool (`Budget::limit(pool)`; `CommandMemory` counts MiB, so it is weighted) and one per
  conversation in each pool, of `per_conversation_share` (at least one). An ask larger than the share is
  admitted without a seat, since a memory reservation cannot be split.
- With `tokens_per_minute`, one bucket refills continuously and a `ModelCalls` ask charges its estimate. Tokens
  are a rate: a cancelled call does not return them. An ask over the whole rate is `Refused::TooLarge`.
- An ask whose wait runs out is `Busy { retry_after: Some(RETRY_AFTER) }`: the run parks and asks again, and
  never fails for a busy slot.
- `snapshot()` reads the free permits and counts waiting asks.

**One process only.** Two replicas each admit the whole budget, so each sets its own share. `StoreAdmission` is
undecided (ADR 0065). No environment variable: `adam-service` builds the budget from `MAX_*` and
`MODEL_TOKENS_PER_MINUTE`.

Tests: `cargo test -p adam-admission-local` runs
[`admission_conformance!`](../adam-admission-testkit/README.md) and cases of its own (a full limit refuses the
next with `Busy`, a waiting ask is admitted when room frees, `TooLarge`, the token bucket). `tests/device.rs`
runs `Throttled` over a `FakeDevice`.
