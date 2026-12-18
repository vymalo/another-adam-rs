# The promotion pass suite

```rust
adam_memory_testkit::reviewer_conformance!(crate::make);
adam_memory_testkit::reviewer_conformance!(crate::make, crate::make_unreachable);
```

The cases never compare verdicts (a model is not deterministic); the calling crate needs `tokio` with `macros`.
The cases are also plain functions in `reviewer_cases` taking a `&dyn Reviewer`.

| Case | What it proves |
|---|---|
| `a_verdict_always_has_a_bounded_reason` | a verdict passes `Verdict::validate`: a non-blank reason within the bound |
| `the_same_candidate_twice_is_reviewed_independently` | a candidate, another, and the first again are each reviewed: no hidden state a re-review lacks |
| `an_unreachable_reviewer_is_a_transient_error` (only with the second argument) | a reviewer that cannot answer is an `Err` of class `Transient`, never a verdict |

## The promotion pass suite
