# adam-memory-testkit: promotion and reviewer suites

## The promotion rule

The rule (`adam_memory::{evidence, candidates}`) is pure, so `promotion_conformance!` takes **no adapter**. It holds another implementation, or a host's wrapper, to the same cases. The cases run against a `Rule`, two plain function pointers.

```rust
adam_memory_testkit::promotion_conformance!();  // the reference rule
adam_memory_testkit::promotion_conformance!(Rule::new(my_evidence, my_candidates));
```

The expression may name items of the calling module. The caller needs `tokio` (`macros`, `rt-multi-thread`). The cases are also public functions in `promotion_cases`. `record(..)`, `lesson(..)`, `promotion_now()` and `days_ago(n)` build fixtures at a fixed "now" (day 100 after the epoch).

## The reviewer

`ApproveAll::new(reason)`, `RejectAll::new(reason)` and `UnreachableReviewer` (always `ReviewError::Unavailable`, `Transient`) are **test-only** `Reviewer`s and never a default. `candidate()` is a candidate the reference rule makes.

`reviewer_conformance!(make[, make_unreachable])` takes a `fn() -> DynReviewer`. It never compares verdicts, because a model is not deterministic.

| Case | Proves |
|---|---|
| `a_verdict_always_has_a_bounded_reason` | `Verdict::validate`: a non-blank reason within the bound |
| `the_same_candidate_twice_is_reviewed_independently` | no hidden state a re-review lacks |
| `an_unreachable_reviewer_is_a_transient_error` | needs the second argument: `Err` of class `Transient`, never a verdict |
