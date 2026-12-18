# Overview

ADR 0081
decisions 4, 5 and 10; slices M1 and M2a: a double that answers another scope, or writes twice for
one key, fails the suite. The evidence suite is slice S2, and the promotion suite slice S3, and the reviewer suite and test reviewers S4, of
ADR 0093.

Forgetting (a deletion through the port, not a retirement) has its own cases in both suites:
L1 `forget_deletes_the_problem_and_only_that_one`, `forget_reaches_only_its_scope` and
`forget_takes_the_stored_root_cause_and_frees_its_place`; L2 `forget_deletes_the_lesson_not_merely_retires_it`,
`forget_reaches_only_its_audience_and_frees_its_place` and `forget_takes_the_stored_root_cause`, and
the two-scope, empty-audience and empty-scope cases also forget. The doubles `ForgetAnyScopeSiMemory`
(a forget that deletes in every scope) and `RetiringForgetMemory` (a forget that only retires) must fail them.
