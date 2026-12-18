# Scope

One process. Nothing is persisted and nothing crosses a process: two replicas each admit up to
the whole budget, so a deployment that runs several workers sets each one's ceiling to its share.
Counting several replicas in the run store is `StoreAdmission`, which ADR 0065 leaves undecided.

## Environment

None. The budget is built by the binary that composes it: `adam-service`'s settings do it from the
`MAX_*` and `MODEL_TOKENS_PER_MINUTE` variables (see `crates/adam-service/README.md`).

## Tests

`cargo test -p adam-admission-local` runs the conformance suite
([`admission_conformance!`](../../adam-admission-testkit/README.md)) in `tests/conformance.rs`, which
also adds:

* `twenty_runs_fill_a_limit_of_twenty_and_never_a_twenty_first`: twenty runs held, the twenty-first
  refused with `Busy { retry_after }` and class `RateLimited`, then admitted once one ends;
* `an_ask_that_waits_is_admitted_when_room_frees_in_time`: an ask parks, the report counts it, a
  freed permit wakes it;
* `an_ask_over_the_pool_limit_can_never_fit`: `TooLarge`, class `Invalid`, not retryable;
* `one_conversation_takes_half_of_a_pool_of_twenty`;
* `the_token_bucket_meters_a_model_call` and `a_budget_without_a_token_rate_reports_no_bucket`.
