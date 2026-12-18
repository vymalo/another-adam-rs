# The promotion pass suite (3)

| Case | Proves |
|---|---|
| `the_same_evidence_twice_is_one_lesson` | two passes, in turn and at once, leave one lesson |
| `a_rejected_candidate_is_never_served` | a reject writes nothing, is reported, and the next pass asks again |
| `one_l1_scope_alone_is_never_a_candidate` | the judge is not asked |
| `a_failed_judge_advances_nothing` | `Err` of class `Transient`, no lesson; the same input succeeds when the judge is back |
| `a_verdict_that_breaks_the_rule_is_refused` | an approval for a problem the rule did not make a candidate writes nothing |
| `a_deferred_candidate_is_judged_again` | asked again with nothing resubmitted by L1 |
| `the_watermark_selects_what_l1_resubmits` | first pass sends all, the next only what changed, never backwards |
| `two_scopes_never_see_each_other` | scope A's pass writes nothing in scope B, B does not count A's L1 scopes |
