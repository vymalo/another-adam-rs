# The promotion pass suite (4)

Doubles, each failing one case (the testkit's `pass_tests` prove it): `pass_doubles::WatermarkAlwaysAdvances`
(answers `Ok` with a moved watermark on a failure; `a_failed_judge_advances_nothing`), `records_on_reject`
(`a_rejected_candidate_is_never_served`), `promotes_one_l1_scope_alone` (`one_l1_scope_alone_is_never_a_candidate`)
and `TrustsAnyIdFromTheJudge` (`a_verdict_that_breaks_the_rule_is_refused`). The cases need `tokio` with `macros` and
`rt-multi-thread`.

`promotion_pass_conformance!(make)` expects a judge's "not now" to be `Deferral::Unavailable`, as the built-in's
reviewer says it. An adapter whose judge defers in its own words passes the deferral it says it with:
`promotion_pass_conformance!(make, Deferral::Delegate(String::new()))` (compared by variant; `adam_memory_testkit::Deferral`
is re-exported for it), as `adam-memory-a2a` does against its fake A2A delegate (slice P3). Nothing else is relaxed.
