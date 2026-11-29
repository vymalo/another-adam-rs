# 0093: the evidence

For people: [0093. The seam between L1 and L2 is four ports](../../../docs/decisions/0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md),
which states the decision. This page holds what it was checked against (*verified 2026-11-28 at `7307f866`*, branch
`claude/stoic-fermat-cesk3b`), the exact signatures it changes, who breaks, the contracts it fixes, and how to check a
slice. It amends [0081's page](0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md).

## Amended 2026-11-28: S1 is built

Slice S1 (decisions 1 and 2) is in. What changed, and where it was checked:

| Change | Where | Proof |
|---|---|---|
| `SiMemory` and `Memory` are `#[async_trait]`; the `Arc<T>` forwarding impls await | `crates/adam-memory/src/lib.rs` (`async-trait` and `tokio` are now dependencies of `adam-memory`) | every row of the implementers table below compiles; `cargo clippy --workspace --all-targets` with the features of CLAUDE.md |
| `observe(&self, scope, attempt, observation)`: no `root_cause`; the adapter finds the problem that holds the attempt | `InProcessSiMemory` (`memory.rs`), `FolderSiMemory` (`folder.rs`, `Folder::observe` lists the scope's files and picks the one that holds the attempt) | `an_observation_finds_its_problem_by_the_attempt` |
| `MemoryError::AttemptNotFound(String)`: the attempt id alone, class `NotFound` (it carried the root cause too); `observe` no longer answers `ProblemNotFound` | `crates/adam-memory/src/error.rs` (the exhaustive class test) | `an_attempt_the_scope_does_not_hold_is_not_found` |
| `FolderSiMemory` runs every call's file work on `tokio::task::spawn_blocking`, over an `Arc<Folder>` that keeps the `Mutex` gate and the temp-file-and-rename write | `crates/adam-memory/src/folder.rs` | `tests/folder.rs`, the suite on a folder |
| `PgMemory` has no `runtime` field, no `block_on`, no `block_in_place`, no scoped thread; `connect` and `migrate` are `async`, `from_pool` returns `Self` | `crates/adam-store-postgres/src/memory.rs` | `grep -n "Runtime\|block_in_place\|block_on" crates/adam-store-postgres/src/memory.rs` finds nothing |
| `MongoMemory` moved from the driver's `sync` API to the async one (the `sync` feature of `mongodb` is off); `connect` is `async` | `crates/adam-store-mongodb/src/memory.rs`, `Cargo.toml` | `tests/memory.rs` (database suite) |
| `RedisMemory` moved from `redis::Connection` and `redis::transaction` to a multiplexed async connection per call with WATCH, an atomic pipeline and a retry loop; the workspace `redis` gained `tokio-rustls-comp` | `crates/adam-memory-redis/src/lib.rs`, `Cargo.toml` | `tests/conformance.rs` against a real Redis |
| `si_recall` and `si_record` await the ports; the binaries' wiring awaits `PgMemory::connect` and `MongoMemory::connect` (`for_workers` in `adam-agent` and `l2_memory` in `adam-coder` are `async`; so is the coder's `lessons`) | `crates/adam-llm-agent/src/si_memory.rs`, `bin/adam-agent/src/serve.rs`, `bin/adam-coder/src/serve.rs`, `bin/adam-coder/src/tools/project.rs` | the crates' tests |
| `si_memory_conformance!` and `memory_conformance!` expand `#[::tokio::test(flavor = "multi_thread")]` cases over an `async fn` factory; the cases are `async fn`s | `crates/adam-memory-testkit/src/lib.rs` (the calling crate needs `tokio` as a dev-dependency) | every adapter's suite |

The suite gained four L1 cases and two doubles (seen failing first, the proof of the table below):

| Case | The double that fails it |
|---|---|
| `an_observation_finds_its_problem_by_the_attempt` | `doubles::AttemptBlindSiMemory` (stamps the first attempt of the scope, whatever id is named) |
| `an_attempt_the_scope_does_not_hold_is_not_found` | `doubles::AttemptBlindSiMemory` (never answers `AttemptNotFound`) |
| `a_second_observation_is_ignored` | `doubles::RestampingSiMemory` (a later observation overwrites the first, in the answer and in a recall) |
| `an_observation_is_stamped_once` (kept, without the not-found checks that moved to the case above) | the reference passes it |

The testkit's own tests run each double against its cases and assert the case panics
(`an_attempt_blind_double_fails_the_by_attempt_cases`, `a_restamping_double_fails_the_second_observation_case`).
The tables below are what S1 changed; rows that name `block_on`, sync signatures or root-cause `observe` describe the code before S1.

## Amended 2026-11-29: S2 is built

Slice S2 (decision 3) is in: the `Evidence` port, its in-process reference and its suite. No rule, no reviewer, no database
adapter and no wiring (S3, S4 and 0081's M7 and M8).

| Change | Where | Proof |
|---|---|---|
| `Evidence` (`#[async_trait]`, `Send + Sync + 'static`): `submit(EvidenceDraft) -> MemoryResult<EvidenceRecord>` and `gather(since) -> MemoryResult<Vec<EvidenceRecord>>`; `DynEvidence`; the `Arc<T>` forwarding impl. `Memory` is untouched | `crates/adam-memory/src/lib.rs` | `cargo test -p adam-memory` |
| `EvidenceDraft` (builder), `EvidenceRecord`, `PromotionId`, `EvidenceLimits`, `EvidenceSettings`, `prepare_evidence`, `sort_evidence_freshest_first` | `crates/adam-memory/src/evidence.rs` | unit tests of the id; the suite |
| `InProcessEvidence` over a shareable `InProcessEvidenceStore`, keyed `memory scope -> (promotion id, L1 scope label)` | `crates/adam-memory/src/evidence_memory.rs` | `crates/adam-memory/tests/evidence.rs` (`evidence_conformance!`, one shared store) |
| `MemoryError::{EvidenceFull (Rejected), TooManyOutcomes (Invalid), InconsistentEvidence (Invalid)}` | `crates/adam-memory/src/error.rs` | the exhaustive class test |
| `prepare`'s text helpers became `pub(crate)` and take the scrubber and a bound instead of `LessonSettings`: `root_cause_text`, `body_text`, `key_text`. `prepare` behaves as before | `crates/adam-memory/src/lesson.rs` | the L2 suite and the PostgreSQL, MongoDB and Redis suites compile against it unchanged |
| `evidence_conformance!`, `evidence_cases`, `EvidencePlan`, `evidence_draft`, `at`; four doubles | `crates/adam-memory-testkit/src/lib.rs`, `doubles.rs` | the testkit's own tests |

Decisions the slice made where the ADR was open:

* **A draft, not a record, is submitted.** The agent page above sketched `submit(record) -> ()`. `submit` takes an
  `EvidenceDraft` and returns the stored `EvidenceRecord`, as `Memory::record(LessonDraft) -> Lesson` does. The adapter
  computes `PromotionId::of(scrubbed root cause, audience)` and stamps `submitted`, so a caller cannot file evidence under
  another problem's id and a scrub cannot make two writers disagree. S3's `evidence()` therefore produces drafts.
* **The id** is the full SHA-256 (64 lowercase hex digits) of `normalise(root cause)`, U+001F and the audience, where
  `normalise` trims, collapses every whitespace run to one space and lowercases. The audience is not normalised: it is a key.
* **The upsert key** is `(promotion id, L1 scope label)` inside the `MemoryScope`; the second submission **replaces** the
  first, counts and texts included (a submission is the L1 scope's current totals, not a delta). `gather` keeps
  `last_observed >= since` and orders freshest first, then promotion id, then L1 scope label.
* **Bounds**: `EvidenceLimits` (not `LessonLimits`, whose audience bound does not fit): 4096 records per `MemoryScope`
  (this slice's value), 1 KiB a text field, 200 characters a root cause, 3 last outcomes. Over a bound is refused, never
  evicted or truncated; replacing a stored record in a full scope is allowed.
* **Keys**: the audience and the L1 scope label are validated and bounded, never scrubbed; a label holding the redaction marker is
  refused. No address check on the label (it is opaque, chosen by the pass).
* **Consistency**: a record is refused when no attempt was observed, when runs or conversations are zero or exceed the
  observed attempts, when it holds more last outcomes than attempts, or when `last_observed < first_observed`.
* `InProcessEvidenceStore` is its own store, not a table of `InProcessLessonStore`: a store may implement `Evidence` alone.

The suite (`evidence_cases`, written by `evidence_conformance!`) and the double that fails each case, proven by the
testkit's own tests:

| Case | The double that fails it |
|---|---|
| `two_scopes_never_see_each_other` | `doubles::ScopeBlindEvidence` (one constant scope over the shared store) |
| `the_same_evidence_twice_is_one_record` | `doubles::AppendingEvidence` (appends instead of upserting) |
| `gather_excludes_older_records` | `doubles::SinceBlindEvidence` (`gather` ignores `since`) |
| `a_full_scope_refuses_another_record` | `doubles::EvictingEvidence` (evicts the oldest when full) |
| `submit_then_gather_round_trips`, `a_different_l1_scope_is_a_second_record`, `a_text_is_scrubbed_before_the_write`, `a_text_carrying_the_marker_is_refused`, `evidence_refuses_an_address`, `a_field_over_the_bound_is_refused`, `inconsistent_evidence_is_refused`, `an_empty_key_is_refused`, `an_empty_configured_scope_is_refused`, `sixteen_writers_share_one_scope` | the reference passes them; the rules are `prepare_evidence`'s |

## Amended 2026-11-29: S3 is built

Slice S3 (decision 4) is in: the pure rule, its policy and its suite. No reviewer (S4), no pass, no adapter and no wiring
(0081's M7 and M8); nothing outside the tests calls `evidence` or `candidates`. No trait, no existing value and no
dependency changed (`Cargo.lock` is untouched; `names_address` in `validate.rs` became `pub(crate)` so `evidence` can keep
what `submit` would refuse in L1).

| Change | Where | Proof |
|---|---|---|
| `PromotionPolicy` (`Default` is 0081's draft, plus `wilson_z`), `Candidate`, `wilson_lower_bound`, `evidence`, `candidates` | `crates/adam-memory/src/promotion.rs` (the rule's text is the doc of `candidates`) | the unit tests there (Wilson values below); `crates/adam-memory/tests/promotion.rs` |
| `Rule` (the two functions as pointers), `promotion_cases`, `promotion_conformance!`, `rule_doubles`, the helpers `record`, `lesson`, `promotion_now`, `days_ago` | `crates/adam-memory-testkit/src/promotion.rs`, re-exported by `lib.rs` | `crates/adam-memory/tests/promotion.rs` (the reference) and `tests/promotion_wrapped.rs` (an explicit `Rule`); the testkit's `promotion_tests` run each double against its case and assert the case fails |

The Wilson values the tests pin (z = 1.96, computed by hand and checked against an independent script): 5 of 5 is 0.565508,
6 of 6 is 0.609657, 10 of 10 is 0.722460, 8 of 10 is 0.490157, 0 successes or 0 trials is 0, `z = 0` is the plain rate.
**Consequence of 0081's numbers: five clean successes (0.5655) fail the 0.6 bound, so the default needs six.**

The exact rule (`since = now - window`): a group of live records under one `(promotion id, audience)` is a candidate when
at least `max(min_l1_scopes, 2)` L1 scopes with a success contributed, successes sum to `min_successes`, the runs and
conversations of those scopes sum to `min_runs` and `min_conversations`, the Wilson lower bound of
`successes / (successes + failures)` at `wilson_z` is `>= min_wilson_lower_bound`, no record's newest
`recent_failures_window` outcomes hold a failure, and no `Active` or `Proposed` lesson has the same `PromotionId`.

Decisions the slice made where the ADRs were open:

* **The confidence level.** 0081 names none; `wilson_z` is a policy field, default 1.96 (95%, *unverified* as 0081's intent).
* **The window.** An attempt (in `evidence`) or a record's `last_observed` (in `candidates`) counts when `>= now - window`,
  inclusive, with no upper bound (a clock ahead of ours is not "outside"). A record is totals over its pass's window, so one
  whose first observation is older counts whole until the pass resubmits it.
* **"The last 3 attempts", across scopes.** A record carries its newest outcomes but not when each happened, and
  `first/last_observed` bound the whole record, so outcomes of two scopes cannot be ordered. The conservative rule: the
  newest `recent_failures_window` outcomes of **every** live record, scopes with no success included, must hold no failure.
  A policy value above `EvidenceLimits::last_outcomes` is capped by what records carry; 0 turns the test off.
* **Scopes that count.** A scope counts toward `min_l1_scopes` only with a success (a scope that only failed is not a source of
  a lesson). The candidate's `l1_scopes` are those labels, sorted. Failures of every live scope still count in the Wilson
  rate. `min_l1_scopes < 2` is read as 2: one scope alone is never a candidate, by construction, not by default.
* **Runs and conversations** are summed over the counted scopes (L1 scopes are keyed by caller, a run belongs to one caller).
  A host that labels one caller's scopes apart can over-count; the reviewer (S4) is the second gate. *Unverified* in the pass,
  which M7 builds.
* **Duplicates.** `candidates` keeps one record per `(promotion id, audience, L1 label)`: the newest `submitted`, then the later
  `last_observed`, then the most attempts, so it is idempotent even over a store that did not upsert.
* **The lesson key.** `Memory` keys a lesson by audience and the *exact* root cause text. `candidates` compares the
  `PromotionId` (the normalised root cause and the audience), which blocks the exact key and its re-spellings. `Proposed` blocks as
  well as `Active` (a review is pending; the port never writes `Proposed`, so `recall` never returns it); `Retired` does not
  (decision 10: kept, and the same root cause may be approved again, which revives it).
* **Decision 10.** Records group by `(promotion id, audience)`, never by id alone: even a forged id cannot merge two audiences,
  so a candidate's audience is the single audience of all its records (the intersection of equal sets). There is no
  "empty intersection" case, because two audiences never reach one group.
* **The candidate's text** is the root cause and remedy of the freshest record (latest `last_observed`, then `submitted`, then the
  greatest L1 label) among the scopes with a success. The shape of `Candidate` (ten fields) is S4's to extend without changing it.
* **Output order**: promotion id, then audience, ascending; `evidence` returns drafts in promotion id order.
* **`evidence` signature.** `evidence(problems, audience, l1_scope, &policy, &EvidenceLimits, now)`: the ADR's `window` is
  `policy.window`, and the limits bound the outcomes, the remedy and the keys exactly as `submit` will. It merges problems whose
  normalised root causes are equal (one `PromotionId`, one L1 label: two drafts would overwrite each other at `submit`), counts
  only attempts with an observation *and* an `observed_at` in the window, and takes the remedy of the **latest successful**
  attempt, else the latest observed one, cut to `field_bytes` at a character boundary.
* **What stays in L1 (decision 10 of 0081).** No draft for a problem whose root cause or remedy names an address or holds the
  redaction marker, whose root cause is blank or over `root_cause_chars`, or for a blank or over-long audience or label (or one
  holding the marker). `evidence_is_never_refused_by_submit` feeds drafts through `InProcessEvidence::submit`. The adapter's
  scrubber runs again at `submit`; if it changes a text into one holding the marker, `submit` refuses it (the same scrubber
  cleaned the L1 text on write, so this needs two different scrubbers).
* **The suite has no adapter.** `promotion_conformance!()` takes an optional `Rule` expression (function pointers); a macro over
  pure functions is still worth having because ADR 0093 names it and a host's wrapper (a setting, a log line) is held to the
  same cases. The module the macro writes does `use super::*;` so the expression can name the caller's items. The five async
  cases build problems through `InProcessSiMemory` with the real clock (observation times are stamped by the adapter) and
  need `tokio` in the caller, like the other suites; the rest are plain `#[test]`s over a fixed "now" (day 100 after the epoch).

The suite and the double that fails each case:

| Case | The double that fails it |
|---|---|
| `a_failure_among_the_last_three_blocks_it` | `rule_doubles::failure_blind` |
| `evidence_outside_the_window_counts_for_nothing` | `rule_doubles::window_blind` |
| `the_same_evidence_twice_is_one_candidate` | `rule_doubles::double_counting` |
| `one_l1_scope_alone_is_never_a_candidate` | `rule_doubles::lone_scope_counted_twice` |
| `a_lesson_never_widens` | `rule_doubles::widening` |
| `an_active_lesson_with_the_key_blocks_it` | `rule_doubles::lesson_blind` |
| the four `below_the_*` cases (runs, conversations, successes, Wilson) | `rule_doubles::threshold_blind` |
| `evidence_counts_the_observed_attempts_in_the_window` | `rule_doubles::window_blind_evidence` |
| `the_default_policy_matches_adr_0081`, `exactly_at_each_threshold_is_a_candidate`, `below_the_scopes_threshold_is_not_a_candidate`, `candidates_come_in_a_stable_order`, `evidence_bounds_merges_and_falls_back`, `evidence_leaves_what_may_not_leave_l1`, `evidence_is_never_refused_by_submit`, `a_resubmitted_pass_makes_one_candidate` | the reference passes them; the rule is `promotion.rs`'s |


## Amended 2026-11-29: S4 is built

Slice S4 (decision 5) is in: the `Reviewer` port, its closed `Verdict`, `ReviewError`, the pure step to a lesson and the test
reviewers. **No agent-backed reviewer, no pass and no wiring** (0081's M7 and M8); nothing outside the tests calls a reviewer. No
existing trait or value changed and no dependency was added (`Cargo.lock` untouched), so nobody breaks. The seam S1 to S4 is
complete.

| Change | Where | Proof |
|---|---|---|
| `Reviewer` (`review(&Candidate) -> Result<Verdict, ReviewError>`, `#[async_trait]`, `Send + Sync + 'static`), `DynReviewer`, the `Arc<T>` forwarding impl, `Verdict`, `MAX_REASON_BYTES`, `ReviewError`, `lesson_draft` | `crates/adam-memory/src/reviewer.rs` | its unit tests: the reason bound equals `LessonLimits::default().field_bytes`, the reason checks, the `ReviewError` class table, a rejection never yields a draft, an approved draft is recorded `Active`, a blank reviewer is refused by `record` |
| `ApproveAll`, `RejectAll`, `UnreachableReviewer`, `candidate()`, `reviewer_cases`, `reviewer_conformance!`, `reviewer_doubles` | `crates/adam-memory-testkit/src/reviewer.rs` | `crates/adam-memory/tests/reviewer.rs` (the macro against the test reviewers); the testkit's `reviewer_tests`: each double fails its case, and the S4 proof below |

**The S4 proof** ("a rejected candidate is never recorded; a reviewer error carries a class"), in the testkit's `reviewer_tests`:
`a_rejected_candidate_is_never_recorded` runs `candidates()`, `RejectAll`, `lesson_draft` and finds `InProcessMemory` empty;
`an_approved_candidate_is_one_active_lesson` records one `Active` lesson with the candidate's labels as sources (twice, still one);
`a_reviewer_error_carries_a_class_and_records_nothing` runs `UnreachableReviewer` and gets `ErrorClass::Transient`, retryable.

Decisions the slice made where the ADRs were open:

* **Where a reason is checked.** At construction, by the reviewer's side: `Verdict::approve` and `Verdict::reject` return
  `ReviewError::EmptyReason` (blank after trim) or `ReasonTooLong` (over `MAX_REASON_BYTES`, 1024 bytes). The bound is a lesson
  field's (`LessonLimits::default().field_bytes`), a constant here and not the deployment's configured limit, because a verdict
  is not stored; a unit test pins the two equal. The variants stay public (CLAUDE.md rule 3: a closed enum a host matches
  exhaustively), so a value can be built by hand: `Verdict::validate` checks one, the conformance case
  `a_verdict_always_has_a_bounded_reason` holds every adapter to it, and `lesson_draft` fails closed (`None`) for an approval that
  fails it. A bad reason is an error, never a silent verdict.
* **`ReviewError`.** `Unavailable { source }` is `Transient` (the model is unreachable, a timeout); `EmptyReason`,
  `ReasonTooLong` and `Malformed { reason }` are `Invalid` (it answered badly). `#[non_exhaustive]` like `MemoryError`, with an
  exhaustive class test. Nothing maps to `Reject`: the pass records a rejection as a decision and retries an error.
* **`lesson_draft(candidate, verdict, reviewer: &str) -> Option<LessonDraft>`.** `Some` only for `Approve`; the draft has the
  candidate's audience, root cause and remedy, an **empty rationale** (the reviewer's reason is the reviewer's: the pass logs it,
  L2 does not serve it) and no anchors. Provenance: sources are the candidate's `l1_scopes` (opaque labels), the **review label is
  `reviewer` alone**, not `"<reviewer>: <reason>"`: 0081 decision 9 names "the reviewer's alias, or the run", and a reason of 1 KiB
  would push a joined label over the same 1 KiB field bound `prepare` applies to a label. A plain `&str`, not a `ReviewId` newtype:
  `LessonProvenance::review` is a `String` already. A blank `reviewer` is refused by `Memory::record` (`EmptyField`), tested.
* **The recorded lesson's state.** `prepare` stamps `Active`, so `Memory::record` of an approved draft is the approval: the lesson
  is served at once and the pass has no promotion step. `Proposed` stays a state the port never writes (0081 decisions 8 and 9;
  `candidates` still treats a `Proposed` lesson as blocking). `Memory`'s semantics did not change. A retried pass records the same
  root cause and updates the one lesson (`created` kept).
* **The macro.** `reviewer_conformance!` is kept because an agent-backed reviewer can fail three ways a type does not stop (a blank
  reason, state across reviews, "cannot answer" becoming a `Reject`), and each has a double that fails the case. It never compares
  verdicts (a model is not deterministic). The unreachable case runs only when the adapter passes a second `fn() -> DynReviewer`
  built on the same adapter pointed at nothing, since that cannot be induced generically.
* **`Candidate` is `#[non_exhaustive]`**, so the testkit cannot build one: `candidate()` makes one through `candidates()` over
  `record(..)`, and the unit tests inside `adam-memory` build it by literal.
* **Not done, on purpose:** an agent-backed reviewer, the pass that runs `evidence`, `submit`, `gather`, `candidates`, `review`
  and `record`, and any wiring or binary change (0081's M7 and M8).

## Amended 2026-11-29: the score is pluggable

The owner, on the six clean successes the defaults need: "Keep 6. I hope that we can easily swap the algo used here (Wilson
lower bound) so that another developer can choose something else." So the defaults stay (Wilson lower bound at z = 1.96,
minimum 0.6, **6 clean successes the effective minimum**) and the algorithm is a strategy.

* **API** (`crates/adam-memory/src/promotion.rs`): `trait SuccessScore: Send + Sync + Debug` with
  `fn score(&self, successes: u64, total: u64) -> f64`; `WilsonLowerBound { z }` (default 1.96, calls `wilson_lower_bound`,
  which stays a public helper); `PlainRate`. `PromotionPolicy.score: Arc<dyn SuccessScore>` with the builder
  `score(impl SuccessScore + 'static)`. Renamed: `min_wilson_lower_bound` to `min_score` (and `.min_wilson_lower_bound(..)` to
  `.min_score(..)`), `wilson_z` removed (it is `WilsonLowerBound::z`), `Candidate::wilson_lower_bound` to `Candidate::score`.
* **Equality.** `PromotionPolicy` is `Clone` (the scorer is shared) and `Debug` (the scorer's own), no longer `PartialEq`:
  nothing compared policies, and two scorers cannot be compared. Compare the fields.
* **Fail closed.** A score that is NaN or outside `0.0..=1.0` is not a candidate (`candidate_of`), whatever `min_score`.
* **It is only the confidence test.** Rules 1, 2, 3, 5 and 6 are untouched by a scorer.
* **Evidence.** The Wilson values stay unit tests of `WilsonLowerBound` (5 of 5 is 0.565508, 6 of 6 is 0.609657, 10 of 10 is
  0.722460, 8 of 10 is 0.490157). The suite gained `a_custom_score_decides_the_confidence_test`,
  `a_custom_score_never_bypasses_the_other_rules` and `a_score_outside_zero_to_one_fails_closed`, and the double
  `rule_doubles::score_blind()` fails the first and the last.

## What exists today

| Fact | Where |
|---|---|
| `SiMemory`: sync `record(&Scope, AttemptDraft) -> MemoryResult<Problem>`, `observe(&Scope, root_cause: &str, &AttemptId, Observation) -> MemoryResult<Problem>`, `recall(&Scope)`, `sweep(&Scope, Timestamp) -> MemoryResult<u64>` | `crates/adam-memory/src/lib.rs:128`, `observe` at `:151` |
| `Memory`: sync `record(LessonDraft) -> MemoryResult<Lesson>`, `recall(&Audience)`, `retire(&Audience, &str)` | `crates/adam-memory/src/lib.rs:211` |
| `Arc<T>` forwarding impls of both | `crates/adam-memory/src/lib.rs:177`, `:253` |
| `AttemptId::for_call(run: RunId, call_id: &str)` is `<run>/tool:<call id>`; its doc names the outcome observer as the second user | `crates/adam-memory/src/types.rs:30` |
| `Observation { outcome, detail }`, `Outcome::{Success, Failure}` (closed) | `crates/adam-memory/src/types.rs:74`, `:95` |
| `LessonState::{Proposed, Active, Retired}`; `Proposed` is "not written by the port: the promotion pass will" | `crates/adam-memory/src/lesson.rs:102` |
| `LessonProvenance.sources` are opaque labels, not L1 keys (a key would name a repository) | `crates/adam-memory/src/lesson.rs:126` |
| `prepare(scope, draft, settings, now)` is the one write path an adapter reuses: scrub, marker, bounds, address check | `crates/adam-memory/src/lesson.rs:321` |
| `Store` is `#[async_trait]`, `Send + Sync + 'static`: the model for decision 1 | `crates/adam-core/src/store/mod.rs:668` |
| `async-trait` is a workspace dependency | `Cargo.toml:80` |
| `Plugin::observe(&self, &HookEvent) -> Result<(), HookError>`: outside the journal, an error is counted and dropped, the event `key` is stable across replays | `crates/adam-plugin/src/lib.rs:356` |
| Core events the observer reads: `ToolCompleted` (`tool.completed`), `ToolFailed` (`tool.failed`), `RunEnded` (`run.ended`) | `crates/adam-plugin/src/events.rs:34`, `:127` |
| `EventHeader { key, run: String, root_run, agent, at }`: no caller, no deployment | `crates/adam-plugin/src/events.rs:152` |
| A tool event carries `tool`, `call_id` and `output` or `reason`; `tool.failed` also when `is_error` | `crates/adam-llm-agent/src/agent.rs:6961` to `:7003` |

## What breaks (decisions 1 and 2)

Every implementer and every caller of the two ports, found with `grep -rn "impl.*SiMemory for\|impl.*Memory for"`:

| Implementer | Where |
|---|---|
| `FolderSiMemory` (std `fs`; its file work moves to `spawn_blocking`) | `crates/adam-memory/src/folder.rs:184` |
| `InProcessSiMemory` | `crates/adam-memory/src/memory.rs:45` |
| `InProcessMemory` | `crates/adam-memory/src/lesson_memory.rs:91` |
| `PgMemory` (owned runtime and `block_in_place`, `PgMemory::block_on`) | `crates/adam-store-postgres/src/memory.rs:405`, bridge at `:273` |
| `MongoMemory` | `crates/adam-store-mongodb/src/memory.rs:122` |
| `RedisMemory` | `crates/adam-memory-redis/src/lib.rs:143` |
| testkit doubles `ScopeBlindSiMemory`, `DoubleWritingSiMemory`, `ScopeBlindMemory`, `DoubleWritingMemory` | `crates/adam-memory-testkit/src/doubles.rs:44`, `:95`, `:142`, `:175` |

| Caller | Where |
|---|---|
| `si_recall` and `si_record` call the ports from an async `Tool::call` (so the folder adapter's file I/O runs on the executor today) | `crates/adam-llm-agent/src/si_memory.rs:142`, `:149`, `:209` |
| the binary's wiring: `FolderSiMemory::open`, `PgMemory::connect`, `MongoMemory::connect` | `bin/adam-agent/src/serve.rs:161`, `:195`, `:223` |
| the suites: `si_memory_conformance!`, `memory_conformance!` | `crates/adam-memory-testkit/src/lib.rs:1218`, `:1373`; per-adapter tests in `crates/adam-memory/tests/`, `crates/adam-store-postgres/tests/memory.rs`, `crates/adam-store-mongodb/tests/memory.rs`, `crates/adam-memory-redis/tests/` |

`adam-coder` wires no memory. Outside this repository, any implementer of either port breaks: S1's pull request and the
READMEs of `adam-memory`, `adam-memory-testkit`, `adam-memory-redis` and the two store crates say so (Rule 2).

## The signatures this decides

```rust
#[async_trait]
pub trait SiMemory: Send + Sync + 'static {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem>;
    async fn observe(&self, scope: &Scope, attempt: &AttemptId, observation: Observation) -> MemoryResult<Problem>;
    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>>;
    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64>;
}

#[async_trait]
pub trait Evidence: Send + Sync + 'static {
    async fn submit(&self, record: EvidenceRecord) -> MemoryResult<()>;                  // upsert by (promotion id, L1 scope label)
    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>>;       // this MemoryScope only
}

#[async_trait]
pub trait Reviewer: Send + Sync + 'static {
    async fn review(&self, candidate: &Candidate) -> Result<Verdict, ReviewError>;       // ReviewError: Classify
}

#[non_exhaustive]
pub enum Verdict { Approve { reason: String }, Reject { reason: String } }
```

`Memory` keeps its three methods, made async. `ReviewError` is a new enum implementing `adam_error::Classify`
(Rule 6); a reviewer that cannot answer is an error, never a `Reject`. The pure rule:

```rust
pub fn evidence(problems: &[Problem], window: Duration, now: Timestamp) -> Vec<EvidenceRecord>;
pub fn candidates(records: &[EvidenceRecord], lessons: &[Lesson], policy: &PromotionPolicy, now: Timestamp) -> Vec<Candidate>;
```

`PromotionPolicy::default()` is the draft in [0081's page](0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md#details-the-decision-leaves-to-the-slices),
"Promotion rule": 30 days, 5 successes, 5 runs, 3 conversations, 2 L1 scopes, Wilson lower bound 0.6, none of the last 3
failed. There is no Wilson computation in the workspace yet (`grep -rn Wilson crates` finds nothing): S3 writes it, and
tests it against known values. The trait signatures above are the contract; parameter names and the `Candidate` field
list are S4's to settle without changing the shape.

## Contracts the slices must hold

* **`Evidence` keys.** Promotion id = hash of the *normalised* root cause and the audience; the normaliser is part of the
  rule's tests, because two spellings of one root cause must meet. The L1 scope label is opaque and never an L1 key (it
  could name a repository: 0081 decision 5).
* **`submit` is idempotent.** The same record twice is one row. A second record for the same key with newer counts
  replaces it (counts are totals over the window, not deltas), so a retried pass is safe.
* **`gather` is bounded by scope.** It never returns another `MemoryScope`'s record, and returns at most a bound the
  adapter documents; a store with no ordered scan does not claim the port.
* **Write rules.** `submit` reuses `prepare`'s scrub, marker and address rules for the root cause and the remedy; a text
  with the marker or an address is refused with a permanent class, as for a lesson.
* **A candidate never widens.** Its audience is the intersection of its sources' (0081 decision 10); an empty
  intersection is no candidate.
* **A reviewer double never ships as a default.** `ApproveAll` and `RejectAll` live in `adam-memory-testkit`; no binary
  names them.

### The observer's mapping (decision 6)

`observe(&HookEvent)` on a `Plugin`, run outside the journal. The key is `AttemptId::for_call(run, call_id)` where
`run` is `header.run` parsed as a `RunId` and `call_id` is the event's `call_id` field.

| Event | Contract |
|---|---|
| `tool.completed` with `tool == "si_record"` | registers the attempt `for_call(run, call_id)` as open for this run; stamps nothing |
| `tool.completed` or `tool.failed` of an outcome tool the deployment names (the coder's checks) | stamps the run's open attempts `Success` or `Failure`, with a scrubbed detail |
| `run.ended` | stamps what is still open: done is `Success`, failed is `Failure` |

A first stamp wins, so a replayed event changes nothing. The attempt's call is `si_record`'s own: the event of a *checks*
call carries the checks call's id, not the attempt's, which is why the observer registers attempts from `si_record`'s
event and stamps later. This table is the contract and M5 owns the rest. Two gaps M5 must close: `EventHeader` has no
caller or deployment, so the observer needs the `Scope` from its construction (a handle, as `SiMemoryHandle` has for the
tools), and its open-attempt table lives in memory, so a restart loses the run's unstamped attempts (an attempt never
observed stays unobserved, which the rule counts as neither a success nor a failure).

## Slices: the proof of each

| Slice | Proof, seen failing first | Depends on |
|---|---|---|
| S1 | break the adapter on purpose: a `observe` that ignores the attempt id, or stamps twice, fails `si_memory_conformance!`; `AttemptNotFound` for an id no problem holds; `PgMemory` carries no `Runtime` field and no `block_in_place`; `cargo nextest run --workspace` with the features of CLAUDE.md; every row of the implementers table compiles | 0081 M1, M2 |
| S2 | `evidence_conformance!`: two `MemoryScope`s on one store; `submit` twice leaves `gather` one record; a marker and an address refused; in-process only, adapters are M7's | S1 |
| S3 | `promotion_conformance!` over `candidates`: one scope alone gives none; the same record twice gives one candidate; a failure in the last three gives none; an active lesson with the key gives none; the audience is the intersection | S2 (types only) |
| S4 | a rejected candidate is not recorded; `ReviewError` has a class for every variant (the exhaustive class test, as `crates/adam-memory/src/error.rs:162`) | S3 |

CLAUDE.md rule 7 applies to nothing here: S1 to S4 add no database suite. The adapters of `Evidence` do, in M7.

## Notes for the other pages

* [0081's page](0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)
  keeps its decisions; its Amended note points here. Its "Details" rows `evidence(l1, window)` and
  `candidates(evidence, lessons, policy)` are the functions of decision 4; "Reviewer `adam.memory-review`" is the first
  adapter of `Reviewer`.
* [ADR 0091](../../../docs/decisions/0091-the-coder-knows-six-more-languages-the-files-every-repository-has.md) names
  its slices L1 to L3; they were renamed LS1 to LS3 on 2026-11-28, so "L1" and "L2" mean the memory tiers here. Write
  "the L1 tier" in prose and "slice S1" for this ADR.

## Checks for this page

```sh
npm --prefix tools/docs-check ci
node tools/docs-check/check-docs.mjs
git ls-tree --name-only origin/main docs/decisions/ | tail -3   # the number is free
tools/commit-lint.sh --message "docs(adr): 0093, the seam between L1 and L2 memory is four ports"
```
