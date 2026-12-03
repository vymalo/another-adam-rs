# adam-memory-testkit

The conformance suites of [`adam_memory::SiMemory`](../adam-memory/README.md) and
[`adam_memory::Memory`](../adam-memory/README.md) and [`adam_memory::Evidence`](../adam-memory/README.md), as the
`si_memory_conformance!`, `memory_conformance!` and `evidence_conformance!` macros, `promotion_conformance!` for the
pure promotion rule, `reviewer_conformance!` for the `Reviewer` port with the test reviewers, and the doubles the suites must reject. Not published
(`publish = false`): it is test code.

[ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)
decisions 4, 5 and 10; slices M1 and M2a: a double that answers another scope, or writes twice for
one key, fails the suite. The evidence suite is slice S2, and the promotion suite slice S3, and the reviewer suite and test reviewers S4, of
[ADR 0093](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md).

## Using it

For L1:

```rust
use std::sync::Arc;

use adam_memory::{DynSiMemory, InProcessSiMemory};
use adam_memory_testkit::Plan;

fn make(plan: &Plan) -> DynSiMemory {
    // `InProcessSiMemory` here; `FolderSiMemory::open(path, plan.settings.clone())` elsewhere.
    Arc::new(InProcessSiMemory::new(plan.settings.clone()))
}

adam_memory_testkit::si_memory_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynSiMemory`. In a file under `tests/`, that is `crate::make`;
keep the function out of the generated module. The cases are synchronous: no runtime is needed.

For L2 (a `static` is a `tokio::sync::OnceCell` read with `adam_cell::get_or_init`, [ADR 0101](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0101-only-tokio-sync-no-std-locks.md); add `adam-cell` to the test's `[dev-dependencies]`):

```rust
use std::sync::Arc;

use adam_cell::OnceCell;

use adam_memory::{DynMemory, InProcessLessonStore, InProcessMemory, MemoryScope};
use adam_memory_testkit::LessonPlan;

fn store() -> &'static InProcessLessonStore {
    static STORE: OnceCell<InProcessLessonStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessLessonStore::new)
}

fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    // A database adapter here would open one database whatever the scope; this reference shares a
    // store so two scopes really are two scopes on one store.
    Arc::new(InProcessMemory::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessLessonStore::clone(store()),
    ))
}

adam_memory_testkit::memory_conformance!(crate::make);
```

`$make` is a path to a `fn(&LessonPlan, &MemoryScope) -> DynMemory`. The macro calls it once per
case with the case's scope, and twice with two scopes for `two_scopes_never_see_each_other`; an
adapter whose instances share one database must build both against it.

For L2 evidence, the same shape as `memory_conformance!`:

```rust
use std::sync::Arc;

use adam_cell::OnceCell;

use adam_memory::{DynEvidence, InProcessEvidence, InProcessEvidenceStore, MemoryScope};
use adam_memory_testkit::EvidencePlan;

fn store() -> &'static InProcessEvidenceStore {
    static STORE: OnceCell<InProcessEvidenceStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessEvidenceStore::new)
}

async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    Arc::new(InProcessEvidence::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessEvidenceStore::clone(store()),
    ))
}

adam_memory_testkit::evidence_conformance!(crate::make);
```

`$make` is an `async fn(&EvidencePlan, &MemoryScope) -> DynEvidence`, called once per case with the case's
scope and twice for `two_scopes_never_see_each_other`.

All three suites take an optional second path, to a `fn() -> bool` whose `false` skips every test
of the suite. This is the hook for a database adapter, whose store is not always reachable: build
it on `adam_core::testing::test_env`, so an unset variable skips the suite and
`ADAM_TEST_REQUIRE_DB=1` fails it instead (the CI switch).

```rust
fn available() -> bool {
    adam_core::testing::test_env("ADAM_TEST_MY_DB_URL").is_some()
}

adam_memory_testkit::memory_conformance!(crate::make, crate::available);
```

The suites assume the store holds nothing under their fixed scopes and audiences. A persistent
adapter must clear those keys before the run, or prefix every scope the macro hands it with a
per-run value.

## The promotion suite

The promotion rule (`adam_memory::{evidence, candidates}`) is pure, so `promotion_conformance!` takes **no adapter**.
It exists so another implementation of the rule, or a host's wrapper of it, is held to the same cases: the
cases run against a `Rule`, the two functions as plain function pointers.

```rust
// The reference rule, `adam_memory::{evidence, candidates}`.
adam_memory_testkit::promotion_conformance!();

// Your own: any `fn`s with `adam_memory`'s signatures.
adam_memory_testkit::promotion_conformance!(adam_memory_testkit::Rule::new(my_evidence, my_candidates));
```

The expression may name items of the calling module (the macro writes `use super::*;` into its module). The
cases that build problems go through `InProcessSiMemory`, so the calling crate needs `tokio` with `macros` and
`rt-multi-thread` as a dev-dependency. The cases are also public functions in `promotion_cases` taking a
`Rule`, for a harness that does not use the macro. `record(..)`, `lesson(..)`, `promotion_now()` and
`days_ago(n)` build evidence records and lessons at a fixed "now" (day 100 after the epoch).

## The reviewer suite and the test reviewers

`ApproveAll`, `RejectAll` and `UnreachableReviewer` are **test-only** `Reviewer`s: each judges nothing and is never a
default (`ApproveAll::new(reason)` and `RejectAll::new(reason)` give a fixed reason; the unreachable one always
answers `ReviewError::Unavailable`, class `Transient`). `candidate()` is a candidate the reference rule makes.

`reviewer_conformance!` is worth having because every agent-backed reviewer must keep three promises a model will
not keep by accident. It takes a `fn() -> DynReviewer` and, optionally, a second one for the same adapter pointed at
nothing:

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

`promotion_pass_conformance!(make)` holds a `PromotionPass` (ADR 0096 slice P1) to the cases below. `make` is
`fn(&PassFixture, &Script) -> DynPromotionPass`: it builds the adapter over the fixture's in-process L1, evidence and
memory, judged by the script. `Script` says `Approve`, `Reject` or `Defer` by promotion id, can take the whole judge
down (`set_down`), and records what it was asked (`asked`); `script.reviewer()` is the built-in adapter's judge, and
`fixture.builtin(&script)` is the reference adapter. `PassStores` puts several fixtures (memory scopes) on one store.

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

Doubles, each failing one case (the testkit's `pass_tests` prove it): `pass_doubles::WatermarkAlwaysAdvances`
(answers `Ok` with a moved watermark on a failure; `a_failed_judge_advances_nothing`), `records_on_reject`
(`a_rejected_candidate_is_never_served`), `promotes_one_l1_scope_alone` (`one_l1_scope_alone_is_never_a_candidate`)
and `TrustsAnyIdFromTheJudge` (`a_verdict_that_breaks_the_rule_is_refused`). The cases need `tokio` with `macros` and
`rt-multi-thread`.

`promotion_pass_conformance!(make)` expects a judge's "not now" to be `Deferral::Unavailable`, as the built-in's
reviewer says it. An adapter whose judge defers in its own words passes the deferral it says it with:
`promotion_pass_conformance!(make, Deferral::Delegate(String::new()))` (compared by variant; `adam_memory_testkit::Deferral`
is re-exported for it), as `adam-memory-a2a` does against its fake A2A delegate (slice P3). Nothing else is relaxed.

## `Plan`

`Plan::default()` injects a scrubber that replaces `SECRET` (`"conformance-secret"`) with
`REDACTION_MARKER` — so a text that holds it is refused — and removes `TOKEN`
(`"conformance-token"`) — so a case can prove a text is scrubbed and then stored. The bounds are
`Limits::default()`, the ADR's. `Plan::new(scrubber)` and `Plan::with_limits(scrubber, limits)`
give a plan of your own; `Plan` is `#[non_exhaustive]`.

`scope(agent)` and `repository_scope(agent)` are the suite's scopes; `draft(root_cause, id)` is a
valid draft with a remedy, a rationale and a prediction.

`LessonPlan::default()` injects the same scrubber with `LessonLimits::default()`. `LessonPlan::new`
and `LessonPlan::with_limits` give one of your own. `audience(name)` is an audience,
`memory_scope(name)` a configured scope, and `lesson_draft(&audience, root_cause)` a valid draft
with a remedy, a rationale and two sources.

`EvidencePlan::default()` injects the same scrubber with `EvidenceLimits::default()` except
`records_per_scope`, which is 32 so the bound case fills a scope in a few writes. `at(ms)` is an instant `ms`
milliseconds after the epoch, and `evidence_draft(&audience, l1_scope, root_cause)` a valid draft (five successes
from five runs and three conversations, three successful last outcomes, observed between `at(1_000)` and
`at(2_000)`, with a remedy).

## What the L1 cases prove

| Case | What it proves |
|---|---|
| `record_then_recall_round_trips` | every field of the problem and its attempt comes back as written |
| `attempts_with_one_root_cause_share_a_problem` | the root cause is the problem's identity; a second attempt extends it; a failed attempt is kept |
| `a_record_lands_once_for_one_key` | a record with an attempt id the problem holds writes no second attempt |
| `recall_answers_only_its_scope` | another agent's, another caller's and another kind's entries are never served |
| `a_text_is_scrubbed_before_the_write` | the stored text no longer holds what the scrubber removed |
| `a_text_carrying_the_marker_is_refused` | a text the scrub marked, or one that already holds the marker, is refused and stores nothing |
| `a_field_over_the_bound_is_refused` | a text over its byte bound, and too many anchors, are refused |
| `a_root_cause_over_the_bound_is_refused` | the character bound is counted in characters, not bytes |
| `a_full_scope_refuses_another_problem` | the scope bound refuses a new root cause, and a sweep frees the room |
| `a_full_problem_refuses_another_attempt` | the attempt bound refuses one more |
| `an_agent_scope_refuses_an_address` | a repository, a path, a URL, a host and an e-mail address are refused in an agent scope and kept in a repository scope |
| `an_observation_is_stamped_once` | the first observation is the record, a failure is kept, and an unknown problem or attempt is `NotFound` |
| `a_sweep_removes_only_what_is_old` | the cutoff is respected, and recall serves the freshest problem first |
| `sixteen_writers_share_one_scope` | the port is `Send + Sync` and one scope keeps every writer's problem |

## What the L2 cases prove

| Case | What it proves |
|---|---|
| `record_then_recall_round_trips` | every field of the lesson, its provenance and its state comes back as written |
| `a_record_lands_once_for_one_key` | one audience and root cause is one lesson: a retried record is one, an update replaces the text and keeps the creation time, and the freshest update is served first |
| `recall_answers_only_its_audience` | another audience's lessons are never served |
| `an_audience_is_not_scrubbed` | the audience is a key: a record and a recall with the same text find the lesson, and an adapter that scrubs the audience misses; a provenance label is stored scrubbed |
| `two_scopes_never_see_each_other` | two configured scopes on one store never read, overwrite or retire each other's lessons — the decisive case of M2 |
| `a_text_is_scrubbed_before_the_write` | the stored text no longer holds what the scrubber removed |
| `a_text_carrying_the_marker_is_refused` | a text the scrub marked, or one that already holds the marker, is refused and stores nothing |
| `a_field_over_the_bound_is_refused` | a text over its byte bound, too many anchors, and too many provenance sources are refused |
| `a_root_cause_over_the_bound_is_refused` | the character bound is counted in characters, not bytes |
| `a_full_audience_refuses_another_lesson` | the audience bound refuses a new root cause, and retiring a lesson frees a slot |
| `a_lesson_refuses_an_address` | a repository, a path, a URL, a host and an e-mail address are refused whatever the audience |
| `a_retired_lesson_is_kept_and_not_served` | a retired lesson is kept and not served, retiring twice is one retirement, an unknown lesson is `NotFound`, and a fresh record serves it again |
| `a_full_audience_refuses_a_revived_lesson` | the bound counts what is served: reviving needs a free slot, and a full audience refuses it |
| `retire_takes_the_stored_root_cause` | `retire` finds a lesson only by the stored, scrubbed root cause; the raw text is `NotFound` |
| `an_empty_key_is_refused` | an empty audience is refused by `recall` and `retire` before anything is read |
| `an_empty_configured_scope_is_refused` | an adapter built with an empty scope refuses `record`, `recall` and `retire` (the macro builds this case's adapter with `memory_scope("")`, which a fixed-scope suite cannot see) |
| `sixteen_writers_share_one_audience` | the port is `Send + Sync` and one audience keeps every writer's lesson |

## What the evidence cases prove

| Case | What it proves |
|---|---|
| `submit_then_gather_round_trips` | every field of the record comes back as written, with the promotion id of the root cause and audience |
| `two_scopes_never_see_each_other` | two configured scopes on one store never see or overwrite each other's evidence, even for one promotion id and one L1 label — the decisive case of S2 |
| `the_same_evidence_twice_is_one_record` | a retried submission is one record, and the second submission's counts replace the first's (not added to them) |
| `a_different_l1_scope_is_a_second_record` | one promotion id from two L1 scope labels is two records, two spellings of a root cause meet under one id, another audience is another id |
| `gather_excludes_older_records` | `gather(since)` keeps a record observed exactly at `since` and drops an older one, freshest first |
| `a_text_is_scrubbed_before_the_write` | the stored text no longer holds what the scrubber removed, and the id is the hash of the scrubbed root cause |
| `a_text_carrying_the_marker_is_refused` | a secret (a text the scrub marked), a marker already in the text, or a label holding the marker is refused and stores nothing |
| `evidence_refuses_an_address` | a repository, a path, a URL, a host and an e-mail address are refused in the root cause and the remedy |
| `a_field_over_the_bound_is_refused` | a text over its byte bound, too many last outcomes and a root cause over its character bound (counted in characters) are refused, not truncated |
| `a_full_scope_refuses_another_record` | a scope at its limit refuses a new record, evicts nothing, and still replaces a stored record |
| `inconsistent_evidence_is_refused` | no observed attempt, more runs or conversations than attempts, no run, more outcomes than attempts, and a last observation before the first are refused |
| `an_empty_key_is_refused` | an empty audience, L1 scope label or root cause is refused |
| `an_empty_configured_scope_is_refused` | an adapter built with an empty scope refuses `submit` and `gather` |
| `sixteen_writers_share_one_scope` | the port is `Send + Sync` and one scope keeps every writer's record |

## What the promotion cases prove

The baseline is two L1 scopes with 5 runs, 3 conversations and 6 clean successes: exactly at three thresholds
and a Wilson lower bound of 0.6097 (the default `SuccessScore`; the score cases plug in others, as `PromotionPolicy::default().score(PlainRate)` does).

| Case | What it proves |
|---|---|
| `the_default_policy_matches_adr_0081` | the defaults are 30 days, 5 successes, 5 runs, 3 conversations, 2 scopes, 0.6 at z 1.96, last 3 |
| `exactly_at_each_threshold_is_a_candidate` | each threshold is `>=`: runs, conversations, scopes, successes, the score (Wilson by default), and a record exactly one window old; the candidate carries the sums, the sorted labels, the score and the freshest record's text |
| `one_l1_scope_alone_is_never_a_candidate` | 100 successes in one scope, a policy asking for one scope, and a second scope that only failed all make none |
| `the_same_evidence_twice_is_one_candidate` | a repeated record, or an older submission of one scope, counts once, in any order; one scope twice is still one scope |
| `a_failure_among_the_last_three_blocks_it` | a failure at any of the three positions blocks, also from a scope with no success; an older failure or a narrower window does not |
| `a_lesson_never_widens` | two audiences' evidence never makes one candidate, the candidate's audience and sources are its records', and a forged promotion id does not merge audiences |
| `evidence_outside_the_window_counts_for_nothing` | a record observed 31 days ago is not read, a wider window reads it |
| `below_the_runs_threshold_is_not_a_candidate`, `below_the_conversations_threshold_is_not_a_candidate`, `below_the_successes_threshold_is_not_a_candidate`, `below_the_scopes_threshold_is_not_a_candidate`, `below_the_wilson_threshold_is_not_a_candidate` | one case per threshold; the Wilson one shows 5 clean successes (0.5655) under 0.6 and a minimum just above the bound refusing it |
| `a_custom_score_decides_the_confidence_test` | a `SuccessScore` of the policy decides the test: 5 clean successes (0.5655 by Wilson) pass under `PlainRate` or a scorer answering 1.0, a scorer answering 0 refuses 6, the minimum is `>=`, and the candidate's `score` is the scorer's |
| `a_custom_score_never_bypasses_the_other_rules` | with a scorer answering 1.0, one scope alone, a recent failure, an active lesson and each of the runs, conversations and successes thresholds still make no candidate |
| `a_score_outside_zero_to_one_fails_closed` | a scorer answering NaN, below 0, above 1 or an infinity makes no candidate, whatever the minimum; 0.0 and 1.0 are valid |
| `an_active_lesson_with_the_key_blocks_it` | an active or proposed lesson of the audience and root cause (also re-spelled) blocks; retired, another audience's and another root cause's do not |
| `candidates_come_in_a_stable_order` | promotion id order, whatever the input order |
| `evidence_counts_the_observed_attempts_in_the_window` | `evidence()` counts observed attempts only, distinct runs and conversations of those, the last outcomes newest first, the remedy of the latest success, and nothing outside the window |
| `evidence_bounds_merges_and_falls_back` | at most 3 last outcomes, the latest attempt's remedy when none succeeded, two spellings of a root cause one draft, no draft for an unobserved problem |
| `evidence_leaves_what_may_not_leave_l1` | a root cause or remedy naming an address yields no draft; an empty audience or label yields none |
| `evidence_is_never_refused_by_submit` | every draft `evidence()` made is accepted by `InProcessEvidence::submit`, under the id of its root cause and audience |
| `a_resubmitted_pass_makes_one_candidate` | problems of two L1 scopes, each submitted twice, gathered: one candidate counting each scope once; one scope alone: none |

## The doubles

The suites ship implementations that are correct but for one rule, so the case that fails names
exactly what it proves:

| Double | What it breaks | The case it fails |
|---|---|---|
| `doubles::ScopeBlindSiMemory` | it stores every scope, but answers the first scope it saw to every recall | `recall_answers_only_its_scope` |
| `doubles::DoubleWritingSiMemory` | it writes every attempt twice, the second under a derived id | `a_record_lands_once_for_one_key` |
| `doubles::ScopeBlindMemory` | it writes every lesson into one bucket whatever scope its adapters are configured with | `two_scopes_never_see_each_other` |
| `doubles::DoubleWritingMemory` | it writes every lesson twice, the second under a derived root cause | `a_record_lands_once_for_one_key` |
| `doubles::AttemptBlindSiMemory` | it stamps the first attempt of the scope, whatever attempt the observation names | `an_observation_finds_its_problem_by_the_attempt`, `an_attempt_the_scope_does_not_hold_is_not_found` |
| `doubles::RestampingSiMemory` | a second observation overwrites the first | `a_second_observation_is_ignored` |
| `doubles::ScopeBlindEvidence` | it writes every record into one bucket whatever scope its adapters are configured with | `two_scopes_never_see_each_other` (evidence) |
| `doubles::AppendingEvidence` | it appends a submission instead of replacing the stored one | `the_same_evidence_twice_is_one_record` |
| `doubles::SinceBlindEvidence` | its `gather` ignores `since` | `gather_excludes_older_records` |
| `doubles::EvictingEvidence` | it evicts the oldest record when full instead of refusing | `a_full_scope_refuses_another_record` |
| `reviewer_doubles::BlankReasonReviewer` | it answers a `Reject` with a blank reason, built by hand | `a_verdict_always_has_a_bounded_reason` |
| `reviewer_doubles::OneShotReviewer` | it answers the first review and fails the second: hidden state | `the_same_candidate_twice_is_reviewed_independently` |
| `reviewer_doubles::RejectsWhenUnreachable` | it maps "cannot answer" to a `Reject` | `an_unreachable_reviewer_is_a_transient_error` |
| `reviewer_doubles::UnreachableAsInvalid` | it reports "cannot answer" as `Invalid`, so the pass would not retry | `an_unreachable_reviewer_is_a_transient_error` |
| `rule_doubles::failure_blind()` | `candidates` ignores the last outcomes | `a_failure_among_the_last_three_blocks_it` |
| `rule_doubles::window_blind()` | `candidates` reads evidence of any age | `evidence_outside_the_window_counts_for_nothing` |
| `rule_doubles::double_counting()` | a repeated record counts as another L1 scope | `the_same_evidence_twice_is_one_candidate` |
| `rule_doubles::lone_scope_counted_twice()` | each record is read as from two scopes | `one_l1_scope_alone_is_never_a_candidate` |
| `rule_doubles::widening()` | every record is filed under the first one's audience and id | `a_lesson_never_widens` |
| `rule_doubles::lesson_blind()` | the lessons are ignored | `an_active_lesson_with_the_key_blocks_it` |
| `rule_doubles::threshold_blind()` | no count threshold, no score test | the `below_the_*` cases |
| `rule_doubles::score_blind()` | the policy's scorer is replaced by one answering 1.0, so a bad score or a refusing scorer is ignored | `a_custom_score_decides_the_confidence_test`, `a_score_outside_zero_to_one_fails_closed` |
| `rule_doubles::window_blind_evidence()` | `evidence()` counts attempts of any age | `evidence_counts_the_observed_attempts_in_the_window` |

The testkit's own tests prove them: `ScopeBlindSiMemory` fails
`recall_answers_only_its_scope`, `DoubleWritingSiMemory` and `DoubleWritingMemory` fail
`a_record_lands_once_for_one_key`, and `ScopeBlindMemory` fails
`two_scopes_never_see_each_other`; for evidence, `ScopeBlindEvidence`, `AppendingEvidence`,
`SinceBlindEvidence` and `EvictingEvidence` fail the cases in the table. Some cases of each suite are
shown able to fail, not the whole suite. The same cases pass against `InProcessSiMemory`, against two
`InProcessMemory` adapters on one `InProcessLessonStore` and against two `InProcessEvidence` adapters on one
`InProcessEvidenceStore`. This is M1's, M2a's and S2's proof: the suites are not ones that any
implementation passes.

## Tests

`cargo test -p adam-memory-testkit` runs the doubles' rejection tests and the reference's passing
cases. The suites themselves run in `adam-memory` (`tests/in_process.rs`, `tests/folder.rs`,
`tests/lesson.rs`, `tests/evidence.rs`, `tests/promotion.rs`, `tests/promotion_wrapped.rs`, `tests/reviewer.rs`, `tests/pass.rs`). The testkit's own `reviewer_tests` run the
S4 proof end to end: `candidates` then `RejectAll` then `lesson_draft` leaves `InProcessMemory` empty, `ApproveAll`
leaves one `Active` lesson (also after a retried pass), and `UnreachableReviewer` is an error of class `Transient`
that records nothing.
