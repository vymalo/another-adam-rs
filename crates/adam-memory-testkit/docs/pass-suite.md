# adam-memory-testkit: the pass suite

`promotion_pass_conformance!(make)` holds a `PromotionPass` (ADR 0096 slice P1) to these cases. `make` is `fn(&PassFixture, &Script) -> DynPromotionPass`: it builds the adapter over the fixture's in-process L1, evidence and memory, judged by the script.

`Script` says `Approve`, `Reject` or `Defer` by promotion id, can take the judge down (`set_down`) and records what it was asked (`asked`). `fixture.builtin(&script)` is the reference adapter. `PassStores` puts several fixtures on one store.

| Case | Proves |
|---|---|
| `the_same_evidence_twice_is_one_lesson` | passes in turn or at once leave one lesson |
| `a_rejected_candidate_is_never_served` | a reject writes nothing; the next pass asks again |
| `one_l1_scope_alone_is_never_a_candidate` | the judge is not asked |
| `a_failed_judge_advances_nothing` | `Transient`, no lesson |
| `a_verdict_that_breaks_the_rule_is_refused` | an approval for a non-candidate writes nothing |
| `a_deferred_candidate_is_judged_again` | asked again, nothing resubmitted |
| `the_watermark_selects_what_l1_resubmits` | all first, then only changes |
| `two_scopes_never_see_each_other` | no cross-scope writes or counts |

Doubles that fail one case each: `WatermarkAlwaysAdvances`, `records_on_reject`, `promotes_one_l1_scope_alone`, `TrustsAnyIdFromTheJudge`.

A judge's "not now" is expected as `Deferral::Unavailable`. An adapter that says it otherwise passes its own, compared by variant: `promotion_pass_conformance!(make, Deferral::Delegate(String::new()))`.
