# adam-memory-testkit: forgetting cases

Deletion through the port has its own cases in each suite, separate from retirement.

- L1: `forget_deletes_the_problem_and_only_that_one`, `forget_reaches_only_its_scope`, `forget_takes_the_stored_root_cause_and_frees_its_place`.
- L2: `forget_deletes_the_lesson_not_merely_retires_it`, `forget_reaches_only_its_audience_and_frees_its_place`, `forget_takes_the_stored_root_cause`.
- Evidence: `forget_deletes_the_records_and_leaves_a_tombstone`, `forget_reaches_only_its_audience_and_frees_its_places`, `forget_never_reaches_another_scope`.
- The pass suite's `a_forgotten_lesson_is_not_promoted_again` holds both passes to it.

Doubles that must fail them: `ForgetAnyScopeSiMemory` (deletes in every scope), `RetiringForgetMemory` (only retires), `UntombstonedEvidence` (no tombstone).

