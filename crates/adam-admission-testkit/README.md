# adam-admission-testkit

The conformance suite of [`adam_budget::Admission`](../adam-budget/README.md), as the `admission_conformance!`
macro. Not published. The macro writes one `#[tokio::test]` per case into the calling crate (ADR 0065, decision 3).

```rust
fn make(plan: &Plan) -> DynAdmission {
    Arc::new(adam_admission_local::LocalAdmission::new(plan.budget()))
}
adam_admission_testkit::admission_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynAdmission` (`crate::make` in `tests/`). The caller needs `tokio` with
`macros`, `rt-multi-thread` and `time`.

| Case | Proves |
|---|---|
| `never_over_the_limit` | 100 asks at once admit exactly the ceiling, and the report says so |
| `a_dropped_holder_..`, `a_cancelled_holder_frees_its_share` | dropping or aborting frees the share at once |
| `a_conversation_keeps_its_share` | no conversation holds more than `Plan::share` |
| `a_snapshot_adds_up` | held equals the permits held, waiting asks counted |
| `a_refusal_names_a_retry_after` | a full pool is `Busy { retry_after: Some(..) }`, `RateLimited` |
| `the_token_bucket_meters_what_it_cannot_refill` | a metered bucket admits a minute's tokens then `TokensPerMinute` (skipped without a rate) |

`Plan::new(pool, limit)` (limit at most `ASKS`, 100), `.share(ratio)`, `.tokens_per_minute(n)`; `Plan::budget()`
is that pool at its ceiling, others unlimited. `Plan::default()` is `ToolCalls` with four, half to one conversation.

The cases are public functions, so an implementation can call one with its own plan. Run
`cargo test -p adam-admission-local`.
