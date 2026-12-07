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

Forgetting (a deletion through the port, not a retirement) has its own cases in both suites:
L1 `forget_deletes_the_problem_and_only_that_one`, `forget_reaches_only_its_scope` and
`forget_takes_the_stored_root_cause_and_frees_its_place`; L2 `forget_deletes_the_lesson_not_merely_retires_it`,
`forget_reaches_only_its_audience_and_frees_its_place` and `forget_takes_the_stored_root_cause`, and
the two-scope, empty-audience and empty-scope cases also forget. The doubles `ForgetAnyScopeSiMemory`
(a forget that deletes in every scope) and `RetiringForgetMemory` (a forget that only retires) must fail them.

The evidence suite's forget cases: `forget_deletes_the_records_and_leaves_a_tombstone`,
`forget_reaches_only_its_audience_and_frees_its_places` and `forget_never_reaches_another_scope`, with the empty-key and
empty-scope cases forgetting too; `UntombstonedEvidence` (a forget that leaves no tombstone) must fail the first. The pass
suite's `a_forgotten_lesson_is_not_promoted_again` holds both the built-in and the delegating pass to it.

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

## The stronger tests (feature `stronger`)

Behind the cargo feature `stronger` (off by default: a pull request builds none of it) the testkit holds the property and
race suites of ADR 0095, slice T6, for the three ports. They are in `adam_memory_testkit::stronger`; the commands are
`sh tools/stronger-tests.sh --only memory` (and `redis`, `postgres`, `mongodb`, which add their adapters' memory suites).

| Port | Model | Property macro | Race macro |
|---|---|---|---|
| `Memory` (L2) | `stronger::lessons::Model` | `memory_properties!(make[, available])` | `memory_races!(make[, available])` |
| `SiMemory` (L1) | `stronger::problems::Model` | `si_memory_properties!(make[, available])` | `si_memory_races!(make[, available])` |
| `Evidence` | `stronger::evidence::Model` | `evidence_properties!(make[, available])` | `evidence_races!(make[, available])` |

`make` is the function the conformance macro of the same port takes. The model is a few hundred lines of plain Rust written
from the port's contract, **not** from an in-process adapter. A property plays `ADAM_TEST_CASES` random sequences
(`ADAM_TEST_MAX_OPS` operations each) against the adapter and the model, compares every answer, and compares the whole state at
the end; a failing sequence is shrunk and printed with its seed and replay line (`ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1`).
The properties write with small bounds (three lessons per audience, three problems per scope, three attempts per problem, four
evidence records per scope) so a sequence meets every limit, and with refused texts, retries, revivals, observations, sweeps and
two scopes on one store. A time the adapter chooses is not predicted: the runner checks that it is stable and ordered, and a
sweep cuts at a recording time it has learned.

The `sixteen_writers_*` conformance cases take the same knob (`Load::smoke(16)`: 16 writers, one round, unless the two variables are set). A race case starts `ADAM_TEST_RACE_WORKERS` writers (32) behind a barrier, on two handles of one store, for
`ADAM_TEST_RACE_ROUNDS` rounds (20); build each handle with fewer connections than workers. The cases, one per invariant:

| Port | Case | Invariant |
|---|---|---|
| `Memory` | `the_audience_limit_holds_under_writers` | exactly the bound's worth of writers win, the rest are `AudienceFull`, the audience serves the winners' lessons |
| `Memory` | `the_last_slot_goes_to_one_writer_when_a_new_lesson_and_a_revival_race` | a revival and a new lesson share one free slot |
| `Memory` | `a_retried_record_lands_once_under_writers` | one key is one lesson with one creation time |
| `Memory` | `a_record_and_a_retire_leave_one_lesson_in_one_state` | the lesson survives whole and is retired by the next retire |
| `Memory` | `concurrent_retirements_answer_one_record` | a retirement is stamped once |
| `Memory`, `SiMemory`, `Evidence` | `two_scopes_racing_never_cross` | each configured scope holds its own bound |
| `SiMemory` | `the_scope_limit_holds_under_writers`, `the_attempt_limit_holds_under_writers` | problems per scope and attempts per problem |
| `SiMemory` | `a_retried_record_lands_once_under_writers`, `the_first_observation_is_the_record_under_writers` | an attempt id is one attempt, observed once |
| `Evidence` | `the_scope_limit_holds_under_writers`, `a_resubmission_replaces_whole_under_writers` | records per scope; a record is one writer's evidence, never a mix |

`stronger::mutants` holds the adapters the suites must reject (`MutantMemory`, `MutantSiMemory`, `MutantEvidence`, each over
an in-process reference with no bound of its own): `Mutation::AfterTheWrite` writes, then counts, and a write that went over
stays written; `Mutation::CheckThenWrite` counts, pauses, then writes. `tests/stronger_mutations.rs` runs the properties and
the races against them and asserts they fail (the properties catch the first; only the races catch the second).
`tests/stronger_properties.rs` and `tests/stronger_races.rs` run the suites against the in-process references.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md):

- [What the L1 cases prove](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md#what-the-l1-cases-prove)
- [What the L2 cases prove](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md#what-the-l2-cases-prove)
- [What the evidence cases prove](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md#what-the-evidence-cases-prove)
- [What the promotion cases prove](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md#what-the-promotion-cases-prove)
- [The doubles](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md#the-doubles)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md#tests)
