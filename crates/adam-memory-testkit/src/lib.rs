//! The conformance suites of [`adam_memory::SiMemory`] and [`adam_memory::Memory`], and the
//! [`Plan`] and [`LessonPlan`] a test writes with.
//!
//! [`si_memory_conformance!`] writes the L1 cases of ADR 0081 decisions 3 to 5 into a module of the
//! implementing crate:
//!
//! * a problem and its attempt round-trip, and attempts with one root cause share a problem;
//! * a record lands once for one attempt key, however often it is retried;
//! * a scope answers only its own entries, never another scope's;
//! * a text is scrubbed before it is stored, and a text that still holds the redaction marker is
//!   refused;
//! * every bound refuses the write it would break, and a sweep frees what it removes;
//! * an agent scope refuses a repository, a path, a URL, a host and an e-mail address, while a
//!   repository scope keeps them;
//! * an observation is stamped once and a failed attempt is kept;
//! * an observation finds its problem by the attempt id alone (ADR 0093 decision 2), an attempt id
//!   the scope does not hold is `AttemptNotFound` of class `NotFound`, and a second observation of
//!   one attempt is ignored;
//! * sixteen writers on one scope leave sixteen problems.
//!
//! [`memory_conformance!`] writes the L2 cases of decisions 4, 5 and 10:
//!
//! * a lesson round-trips, and one audience and root cause is one lesson, updated in place;
//! * an audience answers only its own lessons;
//! * the audience is a key and is never scrubbed, while a provenance label is;
//! * two configured scopes on one store never read, overwrite or retire each other's lessons;
//! * a lesson text is scrubbed or the write is refused, and every bound refuses the write it would
//!   break;
//! * a lesson refuses a repository, a path, a URL, a host and an e-mail address whatever its
//!   audience;
//! * a retired lesson is kept and not served, and `retire` takes the stored, scrubbed root cause;
//! * an empty audience is refused by `recall` and `retire` before anything is read, and an adapter
//!   configured with an empty scope refuses `record`, `recall` and `retire`;
//! * sixteen writers on one audience leave sixteen lessons.
//!
//! [`promotion_conformance!`] writes the cases of the pure promotion rule (ADR 0093 decision 4, slice
//! S3) and takes **no adapter**: the rule is two functions, so the macro runs the cases against a
//! [`Rule`] (`adam_memory::{evidence, candidates}` by default), and another implementation of the
//! rule, or a host's wrapper, is held to the same cases by passing its own. The cases are in
//! [`promotion_cases`] and the doubles they must reject in [`rule_doubles`].
//!
//! [`reviewer_conformance!`] writes the cases of the [`Reviewer`](adam_memory::Reviewer) port (ADR 0093
//! decision 5, slice S4): a verdict's reason is non-blank and bounded, one candidate reviewed twice is
//! reviewed independently, and (given an unreachable instance) a reviewer that cannot answer is a
//! `Transient` error, never a `Reject`. [`ApproveAll`], [`RejectAll`] and [`UnreachableReviewer`] are
//! test-only reviewers, never a default; [`reviewer_doubles`] holds the reviewers the cases must reject.
//!
//! Each case is a function here, so each suite is compiled once and the macro only names it.
//!
//! ```ignore
//! use std::sync::Arc;
//!
//! use adam_memory::{DynSiMemory, InProcessSiMemory};
//! use adam_memory_testkit::Plan;
//!
//! async fn make(plan: &Plan) -> DynSiMemory {
//!     Arc::new(InProcessSiMemory::new(plan.settings.clone()))
//! }
//!
//! adam_memory_testkit::si_memory_conformance!(crate::make);
//! ```
//!
//! ```ignore
//! use std::sync::Arc;
//!
//! use adam_cell::OnceCell;
//!
//! use adam_memory::{DynMemory, InProcessLessonStore, InProcessMemory, MemoryScope};
//! use adam_memory_testkit::LessonPlan;
//!
//! fn store() -> &'static InProcessLessonStore {
//!     static STORE: OnceCell<InProcessLessonStore> = OnceCell::const_new();
//!     adam_cell::get_or_init(&STORE, InProcessLessonStore::new)
//! }
//!
//! async fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
//!     // A database adapter here would open one database whatever the scope; this reference shares
//!     // a store so two scopes really are two scopes on one store.
//!     Arc::new(InProcessMemory::shared(
//!         plan.settings.clone(),
//!         scope.clone(),
//!         InProcessLessonStore::clone(store()),
//!     ))
//! }
//!
//! adam_memory_testkit::memory_conformance!(crate::make);
//! ```
//!
//! `$make` is a path to an `async fn(&Plan) -> DynSiMemory` or an
//! `async fn(&LessonPlan, &MemoryScope) -> DynMemory`: the suites are async, a case is a
//! `#[tokio::test(flavor = "multi_thread")]`, and the calling crate needs `tokio` (with `macros` and
//! `rt-multi-thread`) as a dev-dependency. Either macro also takes a second path, to a
//! `fn() -> bool` whose `false` skips every test of the suite: the hook a database adapter builds
//! on `adam_core::testing::test_env`, so an unset variable skips the suite and
//! `ADAM_TEST_REQUIRE_DB=1` fails it instead. Each suite also ships two doubles the cases must
//! reject: [`doubles::ScopeBlindSiMemory`] and [`doubles::DoubleWritingSiMemory`] for L1, and
//! [`doubles::ScopeBlindMemory`] and [`doubles::DoubleWritingMemory`] for L2.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // a test kit asserts by unwrapping

mod catalog;
pub use catalog::{CatalogHarness, catalog_cases, catalog_entry};
mod catalog_stores;
pub use catalog_stores::{StoreHarness, store_catalog_cases};
mod copies;
pub use copies::{Copies, copy_cases};
pub mod doubles;
mod load;
mod pass;
mod promotion;
mod resolver;
mod reviewer;
mod scopes;
pub use load::Load;
#[cfg(feature = "stronger")]
pub mod stronger;

/// Re-exported for `promotion_pass_conformance!`, which names the deferral a judge's "not now" is.
pub use adam_memory::Deferral;

pub use resolver::person_scope_cases;
pub use scopes::scopes_cases;

pub use pass::{
    MakePass, PassFixture, PassStores, Say, Script, ScriptedReviewer, pass_cases, pass_doubles,
};
pub use promotion::{
    CandidatesFn, EvidenceFn, Rule, days_ago, lesson, promotion_cases, promotion_now, record,
    rule_doubles,
};
pub use reviewer::{
    ApproveAll, RejectAll, UnreachableReviewer, candidate, reviewer_cases, reviewer_doubles,
};

use std::time::Duration;

use adam_core::time::span_of;
use adam_core::{RunId, Timestamp};
use adam_error::{Classify, ErrorClass};
use adam_memory::{
    AttemptDraft, AttemptId, Evidence, EvidenceDraft, EvidenceLimits, EvidenceRecord,
    EvidenceSettings, EvidenceSource, Lesson, LessonDraft, LessonLimits, LessonProvenance,
    LessonSettings, LessonState, Limits, Memory, MemoryError, Observation, Outcome, Place, Problem,
    PromotionId, Provenance, REDACTION_MARKER, Reader, Repository, Scope, Scrubber, Settings,
    SiMemory,
};

pub use adam_memory::{Audience, DynEvidence, DynMemory, DynSiMemory, MemoryScope};

/// A secret the suite's default scrubber replaces with [`REDACTION_MARKER`], so a text that holds
/// it is refused.
pub const SECRET: &str = "conformance-secret";

/// A token the suite's default scrubber removes without leaving the marker, so a case can prove a
/// text is scrubbed and then stored.
pub const TOKEN: &str = "conformance-token";

/// What one conformance run writes with: the injected scrub and the bounds.
///
/// `Plan::default()` scrubs [`SECRET`] into the marker (a refusal) and removes [`TOKEN`] (a
/// scrub), with the ADR's bounds.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Plan {
    /// The scrub and bounds the `$make` adapter is built with.
    pub settings: Settings,
}

impl Plan {
    /// A plan with `scrubber` and the ADR's bounds.
    #[must_use]
    pub fn new(scrubber: Scrubber) -> Self {
        Self {
            settings: Settings::new(scrubber),
        }
    }

    /// A plan with `scrubber` and other bounds.
    #[must_use]
    pub fn with_limits(scrubber: Scrubber, limits: Limits) -> Self {
        Self {
            settings: Settings::new(scrubber).with_limits(limits),
        }
    }
}

impl Default for Plan {
    fn default() -> Self {
        Self::new(Scrubber::new(|text| {
            text.replace(SECRET, REDACTION_MARKER).replace(TOKEN, "")
        }))
    }
}

/// An agent scope of the suite's deployment and caller.
#[must_use]
pub fn scope(agent: &str) -> Scope {
    Scope::agent("conformance", "caller", agent)
}

/// A repository scope of the suite's deployment and caller.
#[must_use]
pub fn repository_scope(agent: &str) -> Scope {
    Scope::repository(
        "conformance",
        "caller",
        agent,
        Repository::new("github.com", "vymalo", "another-adam-rs"),
    )
}

/// A draft with one remedy, a rationale and a prediction, for `root_cause` and attempt `id`.
#[must_use]
pub fn draft(root_cause: &str, id: &str) -> AttemptDraft {
    AttemptDraft::new(
        root_cause,
        AttemptId::new(id),
        Provenance::new(RunId::new(), "conformance"),
    )
    .remedy("restart the worker")
    .rationale("the lease had expired")
    .predicted("the run resumes")
}

/// What one L2 conformance run writes with: the injected scrub and the bounds.
///
/// `LessonPlan::default()` injects the same scrubber `Plan::default()` does, with the bounds of
/// `LessonLimits::default()` (the ADR's, with this slice's anchor and source counts).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct LessonPlan {
    /// The scrub and bounds the `$make` adapter is built with.
    pub settings: LessonSettings,
}

impl LessonPlan {
    /// A plan with `scrubber` and the ADR's bounds.
    #[must_use]
    pub fn new(scrubber: Scrubber) -> Self {
        Self {
            settings: LessonSettings::new(scrubber),
        }
    }

    /// A plan with `scrubber` and other bounds.
    #[must_use]
    pub fn with_limits(scrubber: Scrubber, limits: LessonLimits) -> Self {
        Self {
            settings: LessonSettings::new(scrubber).with_limits(limits),
        }
    }
}

impl Default for LessonPlan {
    fn default() -> Self {
        Self::new(Scrubber::new(|text| {
            text.replace(SECRET, REDACTION_MARKER).replace(TOKEN, "")
        }))
    }
}

/// An audience of the suite's deployment.
#[must_use]
pub fn audience(name: &str) -> Audience {
    Audience::new(name)
}

/// A configured L2 scope of the suite.
#[must_use]
pub fn memory_scope(name: &str) -> MemoryScope {
    MemoryScope::new(name)
}

/// A lesson draft for `root_cause`, served to `audience`, approved by two sources and a reviewer.
#[must_use]
pub fn lesson_draft(audience: &Audience, root_cause: &str) -> LessonDraft {
    LessonDraft::new(
        audience.clone(),
        root_cause,
        LessonProvenance::new(["scope-a", "scope-b"], "the conformance reviewer"),
    )
    .remedy("restart the worker")
    .rationale("the lease had expired")
}

/// The cases, as plain functions for harnesses that do not use the macro.
pub mod cases {
    use super::*;

    async fn record(store: &DynSiMemory, scope: &Scope, root_cause: &str, id: &str) -> Problem {
        store
            .record(scope, draft(root_cause, id))
            .await
            .expect("a valid record is stored")
    }

    /// A problem and its attempt come back as they were written.
    ///
    /// # Panics
    ///
    /// When a field of the stored attempt differs from the draft's.
    pub async fn record_then_recall_round_trips(store: DynSiMemory, _plan: Plan) {
        let scope = scope("round-trip");
        let written = store
            .record(
                &scope,
                draft("the lockfile is stale", "run/tool:1")
                    .remedy("regenerate the lockfile")
                    .rationale("the manifest changed")
                    .predicted("the build resolves its dependencies")
                    .anchors(["the dependency block of the manifest"]),
            )
            .await
            .unwrap();
        assert_eq!(written.root_cause, "the lockfile is stale");
        assert_eq!(written.attempts.len(), 1);
        let attempt = &written.attempts[0];
        assert_eq!(attempt.id, AttemptId::new("run/tool:1"));
        assert_eq!(attempt.remedy, "regenerate the lockfile");
        assert_eq!(attempt.rationale, "the manifest changed");
        assert_eq!(attempt.predicted, "the build resolves its dependencies");
        assert_eq!(attempt.anchors, ["the dependency block of the manifest"]);
        assert_eq!(attempt.provenance.conversation, "conformance");
        assert!(attempt.observed.is_none());
        let recalled = store.recall(&scope).await.unwrap();
        assert_eq!(recalled, vec![written]);
    }

    /// Attempts that name one root cause extend one problem; a failed one is kept.
    ///
    /// # Panics
    ///
    /// When the same root cause opens two problems, or an attempt is lost.
    pub async fn attempts_with_one_root_cause_share_a_problem(store: DynSiMemory, _plan: Plan) {
        let scope = scope("one-problem");
        record(&store, &scope, "the tests time out", "run/tool:1").await;
        record(&store, &scope, "the tests time out", "run/tool:2").await;
        let recalled = store.recall(&scope).await.unwrap();
        assert_eq!(recalled.len(), 1, "one root cause is one problem");
        assert_eq!(recalled[0].attempts.len(), 2, "both attempts are kept");
        assert_eq!(recalled[0].attempts[0].id.as_str(), "run/tool:1");
        assert_eq!(recalled[0].attempts[1].id.as_str(), "run/tool:2");
    }

    /// A record with an attempt key the problem already holds writes one attempt.
    ///
    /// # Panics
    ///
    /// When a retried record writes a second attempt.
    pub async fn a_record_lands_once_for_one_key(store: DynSiMemory, _plan: Plan) {
        let scope = scope("idempotent");
        let draft = draft("the worker dies on a large input", "run/tool:1");
        store.record(&scope, draft.clone()).await.unwrap();
        store.record(&scope, draft).await.unwrap();
        let recalled = store.recall(&scope).await.unwrap();
        assert_eq!(recalled.len(), 1);
        assert_eq!(
            recalled[0].attempts.len(),
            1,
            "a record writes one attempt for one key"
        );
    }

    /// A scope answers only its own entries: another agent's, another caller's, another
    /// person's, a project's, another kind's.
    ///
    /// # Panics
    ///
    /// When a recall serves another scope's problem.
    pub async fn recall_answers_only_its_scope(store: DynSiMemory, _plan: Plan) {
        let a = scope("scope-a");
        let b = scope("scope-b");
        let repository = repository_scope("scope-a");
        let other_caller = Scope::agent("conformance", "another-caller", "scope-a");
        record(&store, &a, "the first problem", "a/tool:1").await;
        record(&store, &b, "the second problem", "b/tool:1").await;
        record(&store, &repository, "the third problem", "r/tool:1").await;
        record(&store, &other_caller, "the fourth problem", "c/tool:1").await;
        let place = Place::Agent("scope-a".to_owned());
        let ada = Scope::of(&Reader::new("ada"), &place);
        let ben = Scope::of(&Reader::new("ben"), &place);
        let ada_everywhere = Scope::of(&Reader::new("ada"), &Place::Person);
        let project = Scope::of(&Reader::new("ada"), &Place::Project("p-1".to_owned()));
        record(&store, &ada, "the fifth problem", "d/tool:1").await;
        record(&store, &ben, "the sixth problem", "e/tool:1").await;
        record(&store, &ada_everywhere, "the seventh problem", "f/tool:1").await;
        record(&store, &project, "the eighth problem", "g/tool:1").await;

        for (scope, root_cause) in [
            (&a, "the first problem"),
            (&b, "the second problem"),
            (&repository, "the third problem"),
            (&other_caller, "the fourth problem"),
            (&ada, "the fifth problem"),
            (&ben, "the sixth problem"),
            (&ada_everywhere, "the seventh problem"),
            (&project, "the eighth problem"),
        ] {
            let recalled = store.recall(scope).await.unwrap();
            assert_eq!(
                recalled.len(),
                1,
                "{:?} must answer one problem, not {recalled:?}",
                scope.holder()
            );
            assert_eq!(recalled[0].root_cause, root_cause);
        }
    }

    /// A text is scrubbed before it is stored.
    ///
    /// # Panics
    ///
    /// When the stored text still holds the token the plan scrubs.
    pub async fn a_text_is_scrubbed_before_the_write(store: DynSiMemory, _plan: Plan) {
        let scope = scope("scrubbed");
        let written = store
            .record(
                &scope,
                draft("the command failed", "s/tool:1")
                    .remedy(format!("retry with {TOKEN} and report")),
            )
            .await
            .unwrap();
        assert_eq!(written.attempts[0].remedy, "retry with  and report");
        assert!(!written.attempts[0].remedy.contains(TOKEN));
    }

    /// A text that still holds the redaction marker after the scrub is refused, and nothing is
    /// stored.
    ///
    /// # Panics
    ///
    /// When the write succeeds, or the refusal stores a problem.
    pub async fn a_text_carrying_the_marker_is_refused(store: DynSiMemory, _plan: Plan) {
        let scope = scope("marker");
        let error = store
            .record(
                &scope,
                draft("the command failed", "m/tool:1").remedy(format!("retry with {SECRET}")),
            )
            .await
            .expect_err("a text the scrub marked is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        let error = store
            .record(
                &scope,
                draft("the command failed", "m/tool:2").predicted(REDACTION_MARKER.to_owned()),
            )
            .await
            .expect_err("a text that already holds the marker is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        assert!(
            store.recall(&scope).await.unwrap().is_empty(),
            "a refused write stores nothing"
        );
    }

    /// A field over its byte bound is refused.
    ///
    /// # Panics
    ///
    /// When the write succeeds.
    pub async fn a_field_over_the_bound_is_refused(store: DynSiMemory, plan: Plan) {
        let scope = scope("field-bound");
        let long = "a".repeat(plan.settings.limits.field_bytes + 1);
        let error = store
            .record(&scope, draft("the output is huge", "b/tool:1").remedy(long))
            .await
            .expect_err("a field over the bound is refused");
        assert!(matches!(error, MemoryError::TooManyBytes { .. }), "{error}");
        let anchors = vec!["an anchor".to_owned(); plan.settings.limits.anchors_per_attempt + 1];
        let error = store
            .record(
                &scope,
                draft("the output is huge", "b/tool:2").anchors(anchors),
            )
            .await
            .expect_err("too many anchors are refused");
        assert!(
            matches!(error, MemoryError::TooManyAnchors { .. }),
            "{error}"
        );
    }

    /// A root cause over its character bound is refused, and one under it is accepted even when
    /// its bytes would exceed the byte bound.
    ///
    /// # Panics
    ///
    /// When the write succeeds over the bound, or a root cause the ADR allows is refused.
    pub async fn a_root_cause_over_the_bound_is_refused(store: DynSiMemory, plan: Plan) {
        let scope = scope("root-cause-bound");
        let long = "é".repeat(plan.settings.limits.root_cause_chars + 1);
        let error = store
            .record(&scope, draft(&long, "c/tool:1"))
            .await
            .expect_err("a root cause over the bound is refused");
        assert!(matches!(error, MemoryError::TooManyChars { .. }), "{error}");
        // 199 characters, 398 bytes: under the character bound, over the byte one.
        let accepted = "é".repeat(plan.settings.limits.root_cause_chars - 1);
        assert!(accepted.len() > plan.settings.limits.root_cause_chars);
        store
            .record(&scope, draft(&accepted, "c/tool:2"))
            .await
            .expect("the bound counts characters, not bytes");
    }

    /// A full scope refuses a new problem, and a sweep frees the room again.
    ///
    /// # Panics
    ///
    /// When the bound is not enforced, or a sweep does not free what it removes.
    pub async fn a_full_scope_refuses_another_problem(store: DynSiMemory, plan: Plan) {
        let scope = scope("scope-bound");
        for i in 0..plan.settings.limits.problems_per_scope {
            record(
                &store,
                &scope,
                &format!("problem {i}"),
                &format!("s/tool:{i}"),
            )
            .await;
        }
        let error = store
            .record(&scope, draft("one problem too many", "s/tool:last"))
            .await
            .expect_err("a full scope refuses a new problem");
        assert!(matches!(error, MemoryError::ScopeFull { .. }), "{error}");
        let future = adam_core::Timestamp::now() + span_of(Duration::from_secs(3600));
        assert_eq!(
            store.sweep(&scope, future).await.unwrap(),
            plan.settings.limits.problems_per_scope as u64,
            "the sweep removes every attempt"
        );
        record(&store, &scope, "one problem too many", "s/tool:last").await;
    }

    /// A problem with as many attempts as it may refuses one more.
    ///
    /// # Panics
    ///
    /// When the bound is not enforced.
    pub async fn a_full_problem_refuses_another_attempt(store: DynSiMemory, plan: Plan) {
        let scope = scope("problem-bound");
        for i in 0..plan.settings.limits.attempts_per_problem {
            record(&store, &scope, "the tests flake", &format!("a/tool:{i}")).await;
        }
        let error = store
            .record(&scope, draft("the tests flake", "a/tool:last"))
            .await
            .expect_err("a full problem refuses another attempt");
        assert!(matches!(error, MemoryError::ProblemFull { .. }), "{error}");
    }

    /// An agent scope refuses a repository, a path, a URL, a host and an e-mail address; a
    /// repository scope keeps the same texts.
    ///
    /// # Panics
    ///
    /// When an agent-scoped write succeeds, or a repository-scoped one is refused.
    pub async fn an_agent_scope_refuses_an_address(store: DynSiMemory, _plan: Plan) {
        let cases = [
            ("repository", "github.com/vymalo/another-adam-rs"),
            ("path", "/etc/passwd"),
            ("URL", "https://example.com/x"),
            ("host", "db.internal:5432"),
            ("e-mail address", "someone@example.com"),
        ];
        let agent_scope = scope("addresses");
        for (index, (what, text)) in cases.iter().enumerate() {
            let error = store
                .record(
                    &agent_scope,
                    draft(&format!("problem {index}"), &format!("a/tool:{index}")).remedy(*text),
                )
                .await
                .expect_err("an agent scope refuses an address");
            assert!(
                matches!(error, MemoryError::NamesAddress { what: found, .. } if found == *what),
                "{text:?}: {error}"
            );
        }
        assert!(
            store.recall(&agent_scope).await.unwrap().is_empty(),
            "the refusals stored nothing"
        );
        let repository_scope = repository_scope("addresses");
        for (index, (_, text)) in cases.iter().enumerate() {
            store
                .record(
                    &repository_scope,
                    draft(&format!("problem {index}"), &format!("r/tool:{index}")).remedy(*text),
                )
                .await
                .expect("a repository scope keeps an address");
        }
        assert_eq!(store.recall(&repository_scope).await.unwrap().len(), 5);
    }

    /// An observation is stamped once, the first wins, and a failure is kept.
    ///
    /// # Panics
    ///
    /// When an observation is lost or overwritten.
    pub async fn an_observation_is_stamped_once(store: DynSiMemory, _plan: Plan) {
        let scope = scope("observation");
        let written = record(&store, &scope, "the build fails", "o/tool:1").await;
        let failed = record(&store, &scope, "the build fails", "o/tool:2").await;
        let second = failed.attempts[1].id.clone();
        let observed = store
            .observe(
                &scope,
                &written.attempts[0].id,
                Observation::new(Outcome::Success, "the build passed"),
            )
            .await
            .unwrap();
        assert_eq!(
            observed.attempts[0].observed.as_ref().unwrap().outcome,
            Outcome::Success
        );
        assert!(observed.attempts[0].observed_at.is_some());
        store
            .observe(
                &scope,
                &second,
                Observation::new(Outcome::Failure, "the build failed again"),
            )
            .await
            .unwrap();
        let recalled = store.recall(&scope).await.unwrap();
        assert_eq!(
            recalled[0].attempts[1].observed.as_ref().unwrap().outcome,
            Outcome::Failure,
            "a failed attempt is kept with its outcome"
        );
        assert_eq!(
            recalled[0].attempts[0].observed.as_ref().unwrap().outcome,
            Outcome::Success,
            "the other attempt keeps its own"
        );
    }

    /// An observation finds its problem by the attempt id alone, among several problems, and
    /// stamps only that attempt.
    ///
    /// # Panics
    ///
    /// When the observation lands on another problem or attempt, or the returned problem is not
    /// the one that holds the attempt.
    pub async fn an_observation_finds_its_problem_by_the_attempt(store: DynSiMemory, _plan: Plan) {
        let scope = scope("by-attempt");
        let first = record(&store, &scope, "the first problem", "f/tool:1").await;
        let second = record(&store, &scope, "the second problem", "f/tool:2").await;
        let third = record(&store, &scope, "the third problem", "f/tool:3").await;
        let observed = store
            .observe(
                &scope,
                &second.attempts[0].id,
                Observation::new(Outcome::Failure, "it did not help"),
            )
            .await
            .expect("the attempt alone finds its problem");
        assert_eq!(observed.root_cause, "the second problem");
        let stamped = observed.attempts[0].observed.as_ref().unwrap();
        assert_eq!(stamped.outcome, Outcome::Failure);
        assert_eq!(stamped.detail, "it did not help");
        let recalled = store.recall(&scope).await.unwrap();
        for problem in [&first, &third] {
            let stored = recalled
                .iter()
                .find(|stored| stored.root_cause == problem.root_cause)
                .unwrap();
            assert!(
                stored.attempts[0].observed.is_none(),
                "{:?} was not observed",
                stored.root_cause
            );
        }
        let stored = recalled
            .iter()
            .find(|stored| stored.root_cause == "the second problem")
            .unwrap();
        assert_eq!(
            stored.attempts[0].observed.as_ref().unwrap().outcome,
            Outcome::Failure
        );
    }

    /// An attempt id the scope does not hold is `AttemptNotFound` (class `NotFound`): one nobody
    /// wrote, and one only another scope holds. Nothing is stamped.
    ///
    /// # Panics
    ///
    /// When the observation succeeds, answers another error, or stamps another scope's attempt.
    pub async fn an_attempt_the_scope_does_not_hold_is_not_found(store: DynSiMemory, _plan: Plan) {
        let held = scope("held");
        let other = scope("not-held");
        let written = record(&store, &held, "the build fails", "n/tool:1").await;
        let not_found = |error: MemoryError| {
            assert!(matches!(error, MemoryError::AttemptNotFound(..)), "{error}");
            assert_eq!(error.class(), ErrorClass::NotFound, "{error}");
        };
        not_found(
            store
                .observe(
                    &held,
                    &AttemptId::new("no such attempt"),
                    Observation::new(Outcome::Success, "nothing"),
                )
                .await
                .expect_err("an attempt nobody wrote is refused"),
        );
        not_found(
            store
                .observe(
                    &other,
                    &written.attempts[0].id,
                    Observation::new(Outcome::Success, "nothing"),
                )
                .await
                .expect_err("another scope's attempt is refused"),
        );
        assert!(
            store.recall(&held).await.unwrap()[0].attempts[0]
                .observed
                .is_none(),
            "a refused observation stamps nothing"
        );
    }

    /// A second observation of one attempt is ignored: the first one, outcome and detail, stays.
    ///
    /// # Panics
    ///
    /// When the second observation changes what the first one stamped, in the answer or in the
    /// store.
    pub async fn a_second_observation_is_ignored(store: DynSiMemory, _plan: Plan) {
        let scope = scope("replayed");
        let written = record(&store, &scope, "the build fails", "r/tool:1").await;
        let attempt = written.attempts[0].id.clone();
        let first = store
            .observe(
                &scope,
                &attempt,
                Observation::new(Outcome::Success, "the build passed"),
            )
            .await
            .unwrap();
        let again = store
            .observe(
                &scope,
                &attempt,
                Observation::new(Outcome::Failure, "later"),
            )
            .await
            .expect("a replayed observation is not an error");
        let kept = again.attempts[0].observed.as_ref().unwrap();
        assert_eq!(kept.outcome, Outcome::Success, "the first is the record");
        assert_eq!(kept.detail, "the build passed");
        assert_eq!(again.attempts[0].observed_at, first.attempts[0].observed_at);
        let recalled = store.recall(&scope).await.unwrap();
        let stored = recalled[0].attempts[0].observed.as_ref().unwrap();
        assert_eq!(stored.outcome, Outcome::Success);
        assert_eq!(stored.detail, "the build passed");
    }

    /// A sweep removes the attempts recorded before its cutoff and keeps the younger ones, and the
    /// freshest problem is served first.
    ///
    /// # Panics
    ///
    /// When the cutoff is not respected, or the order is wrong.
    pub async fn a_sweep_removes_only_what_is_old(store: DynSiMemory, _plan: Plan) {
        let scope = scope("sweep");
        record(&store, &scope, "the old problem", "w/tool:1").await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        let cutoff = adam_core::Timestamp::now();
        tokio::time::sleep(Duration::from_millis(5)).await;
        record(&store, &scope, "the new problem", "w/tool:2").await;
        assert_eq!(
            store.recall(&scope).await.unwrap()[0].root_cause,
            "the new problem",
            "the freshest problem is served first"
        );
        assert_eq!(
            store.sweep(&scope, cutoff).await.unwrap(),
            1,
            "only the attempt older than the cutoff goes"
        );
        let left = store.recall(&scope).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].root_cause, "the new problem");
        assert_eq!(
            store
                .sweep(
                    &scope,
                    adam_core::Timestamp::now() + span_of(Duration::from_secs(3600))
                )
                .await
                .unwrap(),
            1,
            "a cutoff past everything removes the last attempt"
        );
        assert!(store.recall(&scope).await.unwrap().is_empty());
    }

    /// `forget` deletes a problem and every attempt it holds, and no other problem; the attempts
    /// are not found afterwards, a second forget and an unknown root cause answer `false`, and a
    /// later record opens a new problem with one attempt.
    ///
    /// # Panics
    ///
    /// When a forgotten problem is recalled, observed, or keeps an attempt.
    pub async fn forget_deletes_the_problem_and_only_that_one(store: DynSiMemory, _plan: Plan) {
        let scope = scope("forget");
        record(&store, &scope, "the forgotten problem", "f/tool:1").await;
        record(&store, &scope, "the forgotten problem", "f/tool:2").await;
        record(&store, &scope, "the kept problem", "f/tool:3").await;
        assert!(
            store
                .forget(&scope, "the forgotten problem")
                .await
                .expect("a problem the scope holds is forgotten"),
            "forget says there was one"
        );
        let left = store.recall(&scope).await.unwrap();
        assert_eq!(left.len(), 1, "only the kept problem is recalled");
        assert_eq!(left[0].root_cause, "the kept problem");
        let error = store
            .observe(
                &scope,
                &AttemptId::new("f/tool:1"),
                Observation::new(Outcome::Success, "the build passed"),
            )
            .await
            .expect_err("an attempt of a forgotten problem is gone");
        assert!(matches!(error, MemoryError::AttemptNotFound(_)), "{error}");
        assert!(
            !store
                .forget(&scope, "the forgotten problem")
                .await
                .expect("forgetting twice is not an error"),
            "a second forget finds nothing"
        );
        assert!(
            !store.forget(&scope, "no such problem").await.unwrap(),
            "an unknown root cause finds nothing"
        );
        let reopened = record(&store, &scope, "the forgotten problem", "f/tool:4").await;
        assert_eq!(
            reopened.attempts.len(),
            1,
            "a forgotten problem keeps none of its attempts"
        );
    }

    /// `forget` reaches the scope it is given and no other: the same root cause in another scope
    /// stays, and forgetting it in a scope that never held it changes nothing.
    ///
    /// # Panics
    ///
    /// When another scope's problem is forgotten.
    pub async fn forget_reaches_only_its_scope(store: DynSiMemory, _plan: Plan) {
        let (first, second) = (scope("forget-first"), scope("forget-second"));
        record(&store, &first, "the shared root cause", "g/tool:1").await;
        record(&store, &second, "the shared root cause", "g/tool:2").await;
        assert!(store.forget(&first, "the shared root cause").await.unwrap());
        assert!(store.recall(&first).await.unwrap().is_empty());
        assert_eq!(
            store.recall(&second).await.unwrap().len(),
            1,
            "forgetting in one scope forgot the other scope's problem"
        );
        assert!(
            !store.forget(&first, "the shared root cause").await.unwrap(),
            "the first scope no longer holds it"
        );
        assert!(
            store
                .forget(&second, "the shared root cause")
                .await
                .unwrap()
        );
    }

    /// `scopes` lists each scope that holds a problem once, whoever holds it, and no longer lists
    /// one whose last problem is gone.
    ///
    /// # Panics
    ///
    /// When a scope is missing, listed twice, or listed while it is empty.
    pub async fn scopes_lists_every_scope_that_holds_a_problem(store: DynSiMemory, _plan: Plan) {
        let ada = Reader::new("ada");
        let held = [
            scope("scopes"),
            repository_scope("scopes"),
            Scope::of(&ada, &Place::Person),
            Scope::of(&ada, &Place::Agent("scopes".to_owned())),
            Scope::of(&ada, &Place::Project("p-1".to_owned())),
        ];
        assert!(store.scopes().await.unwrap().is_empty(), "an empty memory");
        for (index, scope) in held.iter().enumerate() {
            record(&store, scope, "the first", &format!("a-{index}")).await;
            record(&store, scope, "the second", &format!("b-{index}")).await;
        }
        let mut want = held.to_vec();
        want.sort();
        let mut listed = store.scopes().await.unwrap();
        listed.sort();
        assert_eq!(listed, want);

        for root in ["the first", "the second"] {
            assert!(store.forget(&held[2], root).await.unwrap());
        }
        want.retain(|scope| *scope != held[2]);
        let mut listed = store.scopes().await.unwrap();
        listed.sort();
        assert_eq!(listed, want, "an empty scope is still listed");
    }

    /// `forget` takes the stored, scrubbed root cause, as `recall` shows it; the draft's unscrubbed
    /// text finds nothing. Forgetting frees a place in a full scope.
    ///
    /// # Panics
    ///
    /// When an unscrubbed root cause forgets a problem, the stored one does not, or a forgotten
    /// problem keeps its place.
    pub async fn forget_takes_the_stored_root_cause_and_frees_its_place(
        store: DynSiMemory,
        plan: Plan,
    ) {
        let scope = scope("forget-stored");
        let raw = format!("the lockfile {TOKEN} is stale");
        let written = record(&store, &scope, &raw, "h/tool:0").await;
        assert_eq!(written.root_cause, "the lockfile  is stale");
        assert!(
            !store.forget(&scope, &raw).await.unwrap(),
            "an unscrubbed root cause does not find the problem"
        );
        for i in 1..plan.settings.limits.problems_per_scope {
            record(
                &store,
                &scope,
                &format!("problem {i}"),
                &format!("h/tool:{i}"),
            )
            .await;
        }
        let error = store
            .record(&scope, draft("one problem too many", "h/tool:last"))
            .await
            .expect_err("a full scope refuses a new problem");
        assert!(matches!(error, MemoryError::ScopeFull { .. }), "{error}");
        assert!(
            store
                .forget(&scope, &written.root_cause)
                .await
                .expect("the stored root cause finds the problem")
        );
        record(&store, &scope, "one problem too many", "h/tool:last").await;
    }

    /// Sixteen writers on one scope leave sixteen problems: the port is `Send + Sync`, and one
    /// folder is one scope. The cases need a multi-threaded runtime to run them in parallel.
    ///
    /// # Panics
    ///
    /// When a writer fails or a problem is lost.
    pub async fn sixteen_writers_share_one_scope(store: DynSiMemory, _plan: Plan) {
        let load = crate::Load::smoke(16);
        for round in 0..load.rounds {
            sixteen_writers_share_one_scope_round(&store, load.workers, round).await;
        }
    }

    async fn sixteen_writers_share_one_scope_round(
        store: &DynSiMemory,
        workers: usize,
        round: usize,
    ) {
        let scope = std::sync::Arc::new(scope(&format!("writers-{round}")));
        let mut writers = Vec::new();
        for i in 0..workers {
            let store = std::sync::Arc::clone(store);
            let scope = std::sync::Arc::clone(&scope);
            writers.push(tokio::spawn(async move {
                store
                    .record(
                        &scope,
                        draft(&format!("problem {i}"), &format!("run/tool:{i}")),
                    )
                    .await
                    .expect("a writer's record is stored");
            }));
        }
        for writer in writers {
            writer.await.expect("a writer task does not panic");
        }
        assert_eq!(
            store.recall(&scope).await.unwrap().len(),
            workers,
            "every writer's problem is there"
        );
    }
}

/// The L2 cases, as plain functions for harnesses that do not use the macro.
pub mod lesson_cases {
    use super::*;

    async fn record(memory: &DynMemory, draft: LessonDraft) -> Lesson {
        memory
            .record(draft)
            .await
            .expect("a valid lesson is stored")
    }

    /// A lesson comes back as it was written, served, with its provenance.
    ///
    /// # Panics
    ///
    /// When a field of the stored lesson differs from the draft's.
    pub async fn record_then_recall_round_trips(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("round-trip");
        let written = memory
            .record(
                lesson_draft(&audience, "the lockfile is stale")
                    .remedy("regenerate the lockfile")
                    .rationale("the manifest changed")
                    .anchors(["the dependency block of the manifest"]),
            )
            .await
            .unwrap();
        assert_eq!(written.audience, audience);
        assert_eq!(written.root_cause, "the lockfile is stale");
        assert_eq!(written.remedy, "regenerate the lockfile");
        assert_eq!(written.rationale, "the manifest changed");
        assert_eq!(written.anchors, ["the dependency block of the manifest"]);
        assert_eq!(
            written.provenance.sources,
            ["scope-a".to_owned(), "scope-b".to_owned()]
        );
        assert_eq!(written.provenance.review, "the conformance reviewer");
        assert_eq!(written.state, LessonState::Active);
        assert!(written.retired_at.is_none());
        let recalled = memory.recall(&audience).await.unwrap();
        assert_eq!(recalled, vec![written]);
    }

    /// A second record for one audience and root cause is one lesson: the update replaces its
    /// text and keeps its creation time, and the recall serves the freshest write first.
    ///
    /// # Panics
    ///
    /// When a retried record writes a second lesson, or an update opens another, or the recall
    /// does not serve the freshest update first.
    pub async fn a_record_lands_once_for_one_key(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("one-key");
        let draft = lesson_draft(&audience, "the worker dies on a large input");
        let first = record(&memory, draft.clone()).await;
        let second = record(&memory, draft).await;
        assert_eq!(
            first.created, second.created,
            "an upsert keeps the creation time"
        );
        let recalled = memory.recall(&audience).await.unwrap();
        assert_eq!(recalled.len(), 1, "one key is one lesson");

        let updated = record(
            &memory,
            lesson_draft(&audience, "the worker dies on a large input")
                .remedy("stream the input instead"),
        )
        .await;
        assert_eq!(updated.remedy, "stream the input instead");
        let recalled = memory.recall(&audience).await.unwrap();
        assert_eq!(recalled.len(), 1, "an update does not open another lesson");
        assert_eq!(recalled[0].remedy, "stream the input instead");

        // The recall serves the freshest write first, not the most recently opened lesson.
        record(&memory, lesson_draft(&audience, "a second lesson")).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        record(
            &memory,
            lesson_draft(&audience, "the worker dies on a large input")
                .remedy("cap the input size"),
        )
        .await;
        let recalled = memory.recall(&audience).await.unwrap();
        assert_eq!(recalled.len(), 2);
        assert!(
            recalled[0].updated > recalled[1].updated,
            "the store cannot separate two writes 5 ms apart"
        );
        assert_eq!(
            recalled[0].root_cause, "the worker dies on a large input",
            "the freshest update is served first"
        );
        assert_eq!(recalled[0].remedy, "cap the input size");
    }

    /// An audience answers only its own lessons.
    ///
    /// # Panics
    ///
    /// When a recall serves another audience's lesson.
    pub async fn recall_answers_only_its_audience(memory: DynMemory, _plan: LessonPlan) {
        let a = audience("audience-a");
        let b = audience("audience-b");
        record(&memory, lesson_draft(&a, "the first lesson")).await;
        record(&memory, lesson_draft(&b, "the second lesson")).await;

        for (audience, root_cause) in [(&a, "the first lesson"), (&b, "the second lesson")] {
            let recalled = memory.recall(audience).await.unwrap();
            assert_eq!(
                recalled.len(),
                1,
                "{} must answer one lesson, not {recalled:?}",
                audience.as_str()
            );
            assert_eq!(recalled[0].root_cause, root_cause);
        }
    }

    /// The audience is a key and is never scrubbed, while a provenance label is scrubbed.
    ///
    /// An adapter that scrubs its audience stores under text the caller's `recall` never asks for,
    /// so this case fails on the miss.
    ///
    /// # Panics
    ///
    /// When an adapter scrubs the audience, or stores a label unscrubbed.
    pub async fn an_audience_is_not_scrubbed(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience(&format!("a{TOKEN}b"));
        let written = record(&memory, lesson_draft(&audience, "the key is the audience")).await;
        assert_eq!(written.audience, audience);
        let recalled = memory.recall(&audience).await.unwrap();
        assert_eq!(
            recalled.len(),
            1,
            "the audience was scrubbed, so the recall missed the lesson"
        );
        assert_eq!(recalled[0].root_cause, "the key is the audience");

        let draft = LessonDraft::new(
            audience.clone(),
            "the label is scrubbed",
            LessonProvenance::new([format!("source-{TOKEN}")], format!("reviewer-{TOKEN}")),
        );
        let written = record(&memory, draft).await;
        assert_eq!(
            written.provenance.sources,
            ["source-"],
            "a provenance label is stored scrubbed"
        );
        assert_eq!(written.provenance.review, "reviewer-");
    }

    /// Two configured scopes on one store never see each other's lessons, whether they are
    /// recorded, recalled or retired.
    ///
    /// This is M2's decisive case: an adapter that ignores its configured scope stores both under
    /// one key, so `second` sees `first`'s lesson and fails here.
    ///
    /// # Panics
    ///
    /// When the second scope reads, overwrites or retires the first's lesson.
    pub async fn two_scopes_never_see_each_other(
        first: DynMemory,
        second: DynMemory,
        _plan: LessonPlan,
    ) {
        let audience = audience("shared-audience");
        first
            .record(
                lesson_draft(&audience, "the lockfile is stale").remedy("regenerate the lockfile"),
            )
            .await
            .unwrap();
        assert!(
            second.recall(&audience).await.unwrap().is_empty(),
            "the second scope saw the first scope's lesson"
        );

        let own = second
            .record(lesson_draft(&audience, "the lockfile is stale").remedy("delete the lockfile"))
            .await
            .unwrap();
        assert_eq!(own.remedy, "delete the lockfile");
        assert_eq!(
            first.recall(&audience).await.unwrap()[0].remedy,
            "regenerate the lockfile",
            "the second scope's record overwrote the first scope's lesson"
        );
        assert_eq!(
            second.recall(&audience).await.unwrap()[0].remedy,
            "delete the lockfile"
        );

        second
            .retire(&audience, "the lockfile is stale")
            .await
            .expect("the second scope retires its own lesson");
        assert_eq!(
            first.recall(&audience).await.unwrap().len(),
            1,
            "retiring in one scope retired the other scope's lesson"
        );
        assert!(
            second.recall(&audience).await.unwrap().is_empty(),
            "the retired lesson is no longer served"
        );

        assert!(
            second
                .forget(&audience, "the lockfile is stale")
                .await
                .expect("the second scope forgets its own retired lesson")
        );
        assert_eq!(
            first.recall(&audience).await.unwrap().len(),
            1,
            "forgetting in one scope forgot the other scope's lesson"
        );
        assert!(
            !second
                .forget(&audience, "the lockfile is stale")
                .await
                .unwrap(),
            "the second scope no longer holds it"
        );
        assert!(
            first
                .forget(&audience, "the lockfile is stale")
                .await
                .expect("the first scope still holds its own")
        );
        assert!(first.recall(&audience).await.unwrap().is_empty());
    }

    /// A text is scrubbed before it is stored.
    ///
    /// # Panics
    ///
    /// When the stored text still holds the token the plan scrubs.
    pub async fn a_text_is_scrubbed_before_the_write(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("scrubbed");
        let written = memory
            .record(
                lesson_draft(&audience, "the command failed")
                    .remedy(format!("retry with {TOKEN} and report")),
            )
            .await
            .unwrap();
        assert_eq!(written.remedy, "retry with  and report");
        assert!(!written.remedy.contains(TOKEN));
    }

    /// A text that still holds the redaction marker after the scrub is refused, and nothing is
    /// stored.
    ///
    /// # Panics
    ///
    /// When the write succeeds, or the refusal stores a lesson.
    pub async fn a_text_carrying_the_marker_is_refused(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("marker");
        let error = memory
            .record(
                lesson_draft(&audience, "the command failed")
                    .remedy(format!("retry with {SECRET}")),
            )
            .await
            .expect_err("a text the scrub marked is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        let error = memory
            .record(
                lesson_draft(&audience, "the command failed")
                    .rationale(REDACTION_MARKER.to_owned()),
            )
            .await
            .expect_err("a text that already holds the marker is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        assert!(
            memory.recall(&audience).await.unwrap().is_empty(),
            "a refused write stores nothing"
        );
    }

    /// A field over its byte bound, and too many anchors, are refused.
    ///
    /// # Panics
    ///
    /// When the write succeeds.
    pub async fn a_field_over_the_bound_is_refused(memory: DynMemory, plan: LessonPlan) {
        let audience = audience("field-bound");
        let long = "a".repeat(plan.settings.limits.field_bytes + 1);
        let error = memory
            .record(lesson_draft(&audience, "the output is huge").remedy(long))
            .await
            .expect_err("a field over the bound is refused");
        assert!(matches!(error, MemoryError::TooManyBytes { .. }), "{error}");
        let anchors = vec!["an anchor".to_owned(); plan.settings.limits.anchors_per_lesson + 1];
        let error = memory
            .record(lesson_draft(&audience, "the output is huge").anchors(anchors))
            .await
            .expect_err("too many anchors are refused");
        assert!(
            matches!(error, MemoryError::TooManyAnchors { .. }),
            "{error}"
        );
        let sources = vec!["a source".to_owned(); plan.settings.limits.sources_per_lesson + 1];
        let draft = LessonDraft::new(
            audience.clone(),
            "the output is huge",
            LessonProvenance::new(sources, "the conformance reviewer"),
        );
        let error = memory
            .record(draft)
            .await
            .expect_err("too many sources are refused");
        assert!(
            matches!(error, MemoryError::TooManySources { .. }),
            "{error}"
        );
    }

    /// A root cause over its character bound is refused, and one under it is accepted even when
    /// its bytes would exceed the byte bound.
    ///
    /// # Panics
    ///
    /// When the write succeeds over the bound, or a root cause the ADR allows is refused.
    pub async fn a_root_cause_over_the_bound_is_refused(memory: DynMemory, plan: LessonPlan) {
        let audience = audience("root-cause-bound");
        let long = "é".repeat(plan.settings.limits.root_cause_chars + 1);
        let error = memory
            .record(lesson_draft(&audience, &long))
            .await
            .expect_err("a root cause over the bound is refused");
        assert!(matches!(error, MemoryError::TooManyChars { .. }), "{error}");
        // 199 characters, 398 bytes: under the character bound, over the byte one.
        let accepted = "é".repeat(plan.settings.limits.root_cause_chars - 1);
        assert!(accepted.len() > plan.settings.limits.root_cause_chars);
        memory
            .record(lesson_draft(&audience, &accepted))
            .await
            .expect("the bound counts characters, not bytes");
    }

    /// A full audience refuses a new lesson, and a retired one frees a slot.
    ///
    /// # Panics
    ///
    /// When the bound is not enforced, or retiring does not free its slot.
    pub async fn a_full_audience_refuses_another_lesson(memory: DynMemory, plan: LessonPlan) {
        let audience = audience("audience-bound");
        for i in 0..plan.settings.limits.lessons_per_audience {
            record(&memory, lesson_draft(&audience, &format!("lesson {i}"))).await;
        }
        let error = memory
            .record(lesson_draft(&audience, "one lesson too many"))
            .await
            .expect_err("a full audience refuses a new lesson");
        assert!(matches!(error, MemoryError::AudienceFull { .. }), "{error}");
        memory
            .retire(&audience, "lesson 0")
            .await
            .expect("the oldest lesson is there to retire");
        record(&memory, lesson_draft(&audience, "one lesson too many")).await;
    }

    /// An L2 lesson refuses a repository, a path, a URL, a host and an e-mail address whatever its
    /// audience (ADR 0081 decision 5), and a refusal stores nothing.
    ///
    /// # Panics
    ///
    /// When a lesson naming an address is stored.
    pub async fn a_lesson_refuses_an_address(memory: DynMemory, _plan: LessonPlan) {
        let cases = [
            ("repository", "github.com/vymalo/another-adam-rs"),
            ("path", "/etc/passwd"),
            ("URL", "https://example.com/x"),
            ("host", "db.internal:5432"),
            ("e-mail address", "someone@example.com"),
        ];
        let audience = audience("addresses");
        for (index, (what, text)) in cases.iter().enumerate() {
            let error = memory
                .record(lesson_draft(&audience, &format!("lesson {index}")).remedy(*text))
                .await
                .expect_err("a lesson refuses an address");
            assert!(
                matches!(error, MemoryError::NamesAddress { what: found, .. } if found == *what),
                "{text:?}: {error}"
            );
        }
        assert!(
            memory.recall(&audience).await.unwrap().is_empty(),
            "the refusals stored nothing"
        );
    }

    /// A retired lesson is kept but no longer served; retiring twice is one retirement, and a
    /// fresh record serves it again.
    ///
    /// # Panics
    ///
    /// When a retired lesson is served, its record is lost, or an unknown lesson is retired.
    pub async fn a_retired_lesson_is_kept_and_not_served(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("retired");
        let written = record(&memory, lesson_draft(&audience, "the tests flake")).await;
        let retired = memory
            .retire(&audience, &written.root_cause)
            .await
            .expect("the lesson is there");
        assert_eq!(retired.state, LessonState::Retired);
        assert!(retired.retired_at.is_some());
        assert_eq!(retired.remedy, written.remedy, "the lesson is kept");
        assert!(memory.recall(&audience).await.unwrap().is_empty());

        let again = memory
            .retire(&audience, &written.root_cause)
            .await
            .expect("retiring twice is a no-op");
        assert_eq!(again.retired_at, retired.retired_at, "one retirement");
        assert_eq!(again.created, written.created);

        let error = memory
            .retire(&audience, "no such lesson")
            .await
            .expect_err("an unknown lesson is refused");
        assert!(matches!(error, MemoryError::LessonNotFound(_)), "{error}");

        let revived = record(&memory, lesson_draft(&audience, "the tests flake")).await;
        assert_eq!(revived.state, LessonState::Active);
        assert!(revived.retired_at.is_none());
        assert_eq!(revived.created, written.created, "the lesson is the same");
        assert_eq!(memory.recall(&audience).await.unwrap().len(), 1);
    }

    /// A full audience refuses to revive a retired lesson: the bound counts what is served.
    ///
    /// # Panics
    ///
    /// When a retired lesson is revived without a free slot, or a free slot is refused.
    pub async fn a_full_audience_refuses_a_revived_lesson(memory: DynMemory, plan: LessonPlan) {
        let audience = audience("revive-bound");
        let limit = plan.settings.limits.lessons_per_audience;
        for i in 0..limit {
            record(&memory, lesson_draft(&audience, &format!("lesson {i}"))).await;
        }
        memory
            .retire(&audience, "lesson 0")
            .await
            .expect("the oldest lesson is there to retire");
        record(&memory, lesson_draft(&audience, "lesson 0")).await;
        assert_eq!(
            memory.recall(&audience).await.unwrap().len(),
            limit,
            "a revived lesson fills the freed slot"
        );

        memory
            .retire(&audience, "lesson 1")
            .await
            .expect("lesson 1 is there to retire");
        record(&memory, lesson_draft(&audience, "one lesson too many")).await;
        assert_eq!(
            memory.recall(&audience).await.unwrap().len(),
            limit,
            "the audience serves the limit again"
        );
        let error = memory
            .record(lesson_draft(&audience, "lesson 1"))
            .await
            .expect_err("reviving at the limit would serve one too many");
        assert!(matches!(error, MemoryError::AudienceFull { .. }), "{error}");
        let recalled = memory.recall(&audience).await.unwrap();
        assert_eq!(recalled.len(), limit);
        assert!(
            recalled
                .iter()
                .all(|lesson| lesson.root_cause.as_str() != "lesson 1"),
            "the refused revival left the lesson retired"
        );
    }

    /// `retire` takes the stored, scrubbed root cause; the draft's unscrubbed text is `NotFound`.
    ///
    /// # Panics
    ///
    /// When an unscrubbed root cause retires a lesson, or the stored one is not found.
    pub async fn retire_takes_the_stored_root_cause(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("stored-root-cause");
        let raw = format!("the lockfile {TOKEN} is stale");
        let written = record(&memory, lesson_draft(&audience, &raw)).await;
        assert_eq!(written.root_cause, "the lockfile  is stale");
        let error = memory
            .retire(&audience, &raw)
            .await
            .expect_err("an unscrubbed root cause does not find the lesson");
        assert!(matches!(error, MemoryError::LessonNotFound(_)), "{error}");
        memory
            .retire(&audience, &written.root_cause)
            .await
            .expect("the stored root cause finds the lesson");
    }

    /// `forget` deletes a lesson, whatever its state, and no other: a second forget and an unknown
    /// root cause answer `false`, and a later record writes a new lesson with a new creation time,
    /// where a retired lesson that is recorded again keeps its own.
    ///
    /// # Panics
    ///
    /// When a forgotten lesson is served, or is only retired and so keeps its creation time.
    pub async fn forget_deletes_the_lesson_not_merely_retires_it(
        memory: DynMemory,
        _plan: LessonPlan,
    ) {
        let audience = audience("forget");
        let one = record(&memory, lesson_draft(&audience, "the first lesson")).await;
        record(&memory, lesson_draft(&audience, "the second lesson")).await;
        let retired = record(&memory, lesson_draft(&audience, "the retired lesson")).await;
        memory
            .retire(&audience, &retired.root_cause)
            .await
            .expect("the lesson is there to retire");
        tokio::time::sleep(Duration::from_millis(5)).await;

        assert!(
            memory
                .forget(&audience, &one.root_cause)
                .await
                .expect("a lesson the audience holds is forgotten"),
            "forget says there was one"
        );
        let served = memory.recall(&audience).await.unwrap();
        assert_eq!(served.len(), 1, "only the second lesson is served");
        assert_eq!(served[0].root_cause, "the second lesson");
        assert!(
            !memory.forget(&audience, &one.root_cause).await.unwrap(),
            "a second forget finds nothing"
        );
        assert!(
            !memory.forget(&audience, "no such lesson").await.unwrap(),
            "an unknown lesson finds nothing"
        );
        assert!(
            memory
                .forget(&audience, &retired.root_cause)
                .await
                .expect("a retired lesson is forgotten too"),
            "a retired lesson is deleted, not only unserved"
        );

        let again = record(&memory, lesson_draft(&audience, "the first lesson")).await;
        assert!(
            again.created > one.created,
            "a forgotten lesson is written anew: a retirement would have kept its creation time"
        );
        let again = record(&memory, lesson_draft(&audience, "the retired lesson")).await;
        assert!(
            again.created > retired.created,
            "a forgotten retired lesson is written anew"
        );
    }

    /// `forget` reaches its audience and no other: the same root cause under another audience
    /// stays. Forgetting a served lesson frees its place in a full audience.
    ///
    /// # Panics
    ///
    /// When another audience's lesson is forgotten, or a forgotten lesson keeps its place.
    pub async fn forget_reaches_only_its_audience_and_frees_its_place(
        memory: DynMemory,
        plan: LessonPlan,
    ) {
        let (first, second) = (audience("forget-first"), audience("forget-second"));
        record(&memory, lesson_draft(&first, "the shared lesson")).await;
        record(&memory, lesson_draft(&second, "the shared lesson")).await;
        assert!(memory.forget(&first, "the shared lesson").await.unwrap());
        assert!(memory.recall(&first).await.unwrap().is_empty());
        assert_eq!(
            memory.recall(&second).await.unwrap().len(),
            1,
            "forgetting for one audience forgot the other's lesson"
        );

        let full = audience("forget-bound");
        for i in 0..plan.settings.limits.lessons_per_audience {
            record(&memory, lesson_draft(&full, &format!("lesson {i}"))).await;
        }
        let error = memory
            .record(lesson_draft(&full, "one lesson too many"))
            .await
            .expect_err("a full audience refuses a new lesson");
        assert!(matches!(error, MemoryError::AudienceFull { .. }), "{error}");
        assert!(memory.forget(&full, "lesson 0").await.unwrap());
        record(&memory, lesson_draft(&full, "one lesson too many")).await;
    }

    /// `forget` takes the stored, scrubbed root cause, as `retire` does; the draft's unscrubbed
    /// text finds nothing.
    ///
    /// # Panics
    ///
    /// When an unscrubbed root cause forgets a lesson, or the stored one does not.
    pub async fn forget_takes_the_stored_root_cause(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("forget-stored");
        let raw = format!("the lockfile {TOKEN} is stale");
        let written = record(&memory, lesson_draft(&audience, &raw)).await;
        assert!(
            !memory.forget(&audience, &raw).await.unwrap(),
            "an unscrubbed root cause does not find the lesson"
        );
        assert!(
            memory
                .forget(&audience, &written.root_cause)
                .await
                .expect("the stored root cause finds the lesson")
        );
        assert!(memory.recall(&audience).await.unwrap().is_empty());
    }

    /// An empty audience is refused before anything is read: `recall` and `retire` answer
    /// `EmptyField` for it, whatever the adapter would store behind the key it would build.
    ///
    /// # Panics
    ///
    /// When an empty audience is served instead of refused.
    pub async fn an_empty_key_is_refused(memory: DynMemory, _plan: LessonPlan) {
        let empty = Audience::new("");
        let error = memory
            .recall(&empty)
            .await
            .expect_err("an empty audience is refused");
        assert!(
            matches!(error, MemoryError::EmptyField { field: "audience" }),
            "{error}"
        );
        let error = memory
            .retire(&empty, "anything")
            .await
            .expect_err("an empty audience is refused");
        assert!(
            matches!(error, MemoryError::EmptyField { field: "audience" }),
            "{error}"
        );
        let error = memory
            .forget(&empty, "anything")
            .await
            .expect_err("an empty audience is refused");
        assert!(
            matches!(error, MemoryError::EmptyField { field: "audience" }),
            "{error}"
        );
    }

    /// An adapter configured with an empty scope refuses `record`, `recall` and `retire`: every key
    /// and every query carries the scope, and the port refuses an empty one (ADR 0081 decision 4).
    ///
    /// A suite whose adapter is built with a fixed non-empty scope cannot see this half, so the
    /// macro builds this case's adapter with `memory_scope("")`.
    ///
    /// # Panics
    ///
    /// When an empty configured scope is served instead of refused.
    pub async fn an_empty_configured_scope_is_refused(memory: DynMemory, _plan: LessonPlan) {
        let audience = audience("empty-scope");
        let refused = |error: MemoryError| {
            assert!(
                matches!(
                    error,
                    MemoryError::EmptyField {
                        field: "memory scope"
                    }
                ),
                "{error}"
            );
        };
        refused(
            memory
                .record(lesson_draft(&audience, "the lockfile is stale"))
                .await
                .expect_err("record refuses an empty scope"),
        );
        refused(
            memory
                .recall(&audience)
                .await
                .expect_err("recall refuses an empty scope"),
        );
        refused(
            memory
                .retire(&audience, "the lockfile is stale")
                .await
                .expect_err("retire refuses an empty scope"),
        );
        refused(
            memory
                .forget(&audience, "the lockfile is stale")
                .await
                .expect_err("forget refuses an empty scope"),
        );
    }

    /// Sixteen writers on one audience leave sixteen lessons: the port is `Send + Sync`.
    ///
    /// # Panics
    ///
    /// When a writer fails or a lesson is lost.
    pub async fn sixteen_writers_share_one_audience(memory: DynMemory, _plan: LessonPlan) {
        let load = crate::Load::smoke(16);
        for round in 0..load.rounds {
            sixteen_writers_share_one_audience_round(&memory, load.workers, round).await;
        }
    }

    async fn sixteen_writers_share_one_audience_round(
        memory: &DynMemory,
        workers: usize,
        round: usize,
    ) {
        let audience = std::sync::Arc::new(audience(&format!("writers-{round}")));
        let mut writers = Vec::new();
        for i in 0..workers {
            let memory = std::sync::Arc::clone(memory);
            let audience = std::sync::Arc::clone(&audience);
            writers.push(tokio::spawn(async move {
                memory
                    .record(lesson_draft(&audience, &format!("lesson {i}")))
                    .await
                    .expect("a writer's record is stored");
            }));
        }
        for writer in writers {
            writer.await.expect("a writer task does not panic");
        }
        assert_eq!(
            memory.recall(&audience).await.unwrap().len(),
            workers,
            "every writer's lesson is there"
        );
    }
}

/// Write the conformance cases of ADR 0081 decisions 3 to 5 into a `mod si_memory_conformance` of
/// the crate that calls it, for the memory `$make` builds from a [`Plan`].
///
/// `$make` is a path to an `async fn(&Plan) -> DynSiMemory`; in a test file of a crate, that is
/// `crate::make`. Each case is a `#[tokio::test(flavor = "multi_thread")]`, so the calling crate
/// needs `tokio` with `macros` and `rt-multi-thread` as a dev-dependency.
///
/// The second argument, `$available`, is optional: a path to a `fn() -> bool` (sync) whose `false` skips
/// every test of the suite. It exists for a database adapter, whose store is not always reachable:
/// build it on `adam_core::testing::test_env`, so an unset variable skips the suite and
/// `ADAM_TEST_REQUIRE_DB=1` fails it instead (the CI switch).
///
/// ```ignore
/// fn available() -> bool {
///     adam_core::testing::test_env("ADAM_TEST_MY_DB_URL").is_some()
/// }
///
/// adam_memory_testkit::si_memory_conformance!(crate::make, crate::available);
/// ```
#[macro_export]
macro_rules! si_memory_conformance {
    ($make:path $(, $available:path)?) => {
        #[allow(missing_docs)]
        mod si_memory_conformance {
            use super::*;
            use $crate::Plan;

            async fn make(plan: &Plan) -> $crate::DynSiMemory {
                $make(plan).await
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn record_then_recall_round_trips() {
                $(if !$available() { return; })?
                $crate::cases::record_then_recall_round_trips(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn attempts_with_one_root_cause_share_a_problem() {
                $(if !$available() { return; })?
                $crate::cases::attempts_with_one_root_cause_share_a_problem(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_record_lands_once_for_one_key() {
                $(if !$available() { return; })?
                $crate::cases::a_record_lands_once_for_one_key(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn recall_answers_only_its_scope() {
                $(if !$available() { return; })?
                $crate::cases::recall_answers_only_its_scope(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_text_is_scrubbed_before_the_write() {
                $(if !$available() { return; })?
                $crate::cases::a_text_is_scrubbed_before_the_write(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_text_carrying_the_marker_is_refused() {
                $(if !$available() { return; })?
                $crate::cases::a_text_carrying_the_marker_is_refused(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_field_over_the_bound_is_refused() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::cases::a_field_over_the_bound_is_refused(make(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_root_cause_over_the_bound_is_refused() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::cases::a_root_cause_over_the_bound_is_refused(make(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_full_scope_refuses_another_problem() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::cases::a_full_scope_refuses_another_problem(make(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_full_problem_refuses_another_attempt() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::cases::a_full_problem_refuses_another_attempt(make(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_agent_scope_refuses_an_address() {
                $(if !$available() { return; })?
                $crate::cases::an_agent_scope_refuses_an_address(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_observation_is_stamped_once() {
                $(if !$available() { return; })?
                $crate::cases::an_observation_is_stamped_once(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_observation_finds_its_problem_by_the_attempt() {
                $(if !$available() { return; })?
                $crate::cases::an_observation_finds_its_problem_by_the_attempt(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_attempt_the_scope_does_not_hold_is_not_found() {
                $(if !$available() { return; })?
                $crate::cases::an_attempt_the_scope_does_not_hold_is_not_found(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_second_observation_is_ignored() {
                $(if !$available() { return; })?
                $crate::cases::a_second_observation_is_ignored(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_sweep_removes_only_what_is_old() {
                $(if !$available() { return; })?
                $crate::cases::a_sweep_removes_only_what_is_old(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_deletes_the_problem_and_only_that_one() {
                $(if !$available() { return; })?
                $crate::cases::forget_deletes_the_problem_and_only_that_one(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_reaches_only_its_scope() {
                $(if !$available() { return; })?
                $crate::cases::forget_reaches_only_its_scope(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_takes_the_stored_root_cause_and_frees_its_place() {
                $(if !$available() { return; })?
                $crate::cases::forget_takes_the_stored_root_cause_and_frees_its_place(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn scopes_lists_every_scope_that_holds_a_problem() {
                $(if !$available() { return; })?
                $crate::cases::scopes_lists_every_scope_that_holds_a_problem(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn sixteen_writers_share_one_scope() {
                $(if !$available() { return; })?
                $crate::cases::sixteen_writers_share_one_scope(
                    make(&Plan::default()).await,
                    Plan::default(),
                ).await;
            }

            async fn copies(plan: &Plan) -> $crate::Copies {
                [make(plan).await, make(plan).await, make(plan).await]
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn two_copies_converge() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::two_copies_converge(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_forget_on_one_copy_hides_it_on_every_other() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::a_forget_on_one_copy_hides_it_on_every_other(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_copy_forgets_what_it_never_held() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::a_copy_forgets_what_it_never_held(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_problem_recorded_after_a_forget_is_new_everywhere() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::a_problem_recorded_after_a_forget_is_new_everywhere(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn replaying_changes_changes_nothing() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::replaying_changes_changes_nothing(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn changes_tell_what_is_new_since_the_cursor() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::changes_tell_what_is_new_since_the_cursor(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_copy_in_between_carries_the_changes() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::a_copy_in_between_carries_the_changes(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn only_its_own_copy_writes_an_attempt() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::only_its_own_copy_writes_an_attempt(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_change_is_checked_like_a_record() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::a_change_is_checked_like_a_record(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn the_bounds_hold_for_each_copy_and_for_a_recall() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::the_bounds_hold_for_each_copy_and_for_a_recall(copies(&plan).await, plan).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn any_order_of_work_converges() {
                $(if !$available() { return; })?
                let plan = Plan::default();
                $crate::copy_cases::any_order_of_work_converges(copies(&plan).await, plan).await;
            }
        }
    };
}

/// Write the L2 conformance cases of ADR 0081 decisions 4, 5 and 10 into a `mod
/// memory_conformance` of the crate that calls it, for the memory `$make` builds from a
/// [`LessonPlan`] and a [`MemoryScope`].
///
/// `$make` is a path to an `async fn(&LessonPlan, &MemoryScope) -> DynMemory`; in a test file of a
/// crate, that is `crate::make`. The macro calls it with two scopes for
/// [`lesson_cases::two_scopes_never_see_each_other`], so an adapter whose instances share one
/// database must build both against it. Each case is a `#[tokio::test(flavor = "multi_thread")]`,
/// so the calling crate needs `tokio` with `macros` and `rt-multi-thread` as a dev-dependency.
///
/// The second argument, `$available`, is optional: a path to a `fn() -> bool` (sync) whose `false` skips
/// every test of the suite. It exists for a database adapter, whose store is not always reachable:
/// build it on `adam_core::testing::test_env`, so an unset variable skips the suite and
/// `ADAM_TEST_REQUIRE_DB=1` fails it instead (the CI switch).
///
/// ```ignore
/// fn available() -> bool {
///     adam_core::testing::test_env("ADAM_TEST_MY_DB_URL").is_some()
/// }
///
/// adam_memory_testkit::memory_conformance!(crate::make, crate::available);
/// ```
#[macro_export]
macro_rules! memory_conformance {
    ($make:path $(, $available:path)?) => {
        #[allow(missing_docs)]
        mod memory_conformance {
            use super::*;
            use $crate::{LessonPlan, MemoryScope};

            async fn make(plan: &LessonPlan, scope: &MemoryScope) -> $crate::DynMemory {
                $make(plan, scope).await
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn record_then_recall_round_trips() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::record_then_recall_round_trips(
                    make(&plan, &$crate::memory_scope("round-trip")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_record_lands_once_for_one_key() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_record_lands_once_for_one_key(
                    make(&plan, &$crate::memory_scope("one-key")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn recall_answers_only_its_audience() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::recall_answers_only_its_audience(
                    make(&plan, &$crate::memory_scope("audiences")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_audience_is_not_scrubbed() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::an_audience_is_not_scrubbed(
                    make(&plan, &$crate::memory_scope("audience-key")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn two_scopes_never_see_each_other() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::two_scopes_never_see_each_other(
                    make(&plan, &$crate::memory_scope("scope-a")).await,
                    make(&plan, &$crate::memory_scope("scope-b")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_text_is_scrubbed_before_the_write() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_text_is_scrubbed_before_the_write(
                    make(&plan, &$crate::memory_scope("scrubbed")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_text_carrying_the_marker_is_refused() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_text_carrying_the_marker_is_refused(
                    make(&plan, &$crate::memory_scope("marker")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_field_over_the_bound_is_refused() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_field_over_the_bound_is_refused(
                    make(&plan, &$crate::memory_scope("field-bound")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_root_cause_over_the_bound_is_refused() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_root_cause_over_the_bound_is_refused(
                    make(&plan, &$crate::memory_scope("root-cause-bound")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_full_audience_refuses_another_lesson() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_full_audience_refuses_another_lesson(
                    make(&plan, &$crate::memory_scope("audience-bound")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_lesson_refuses_an_address() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_lesson_refuses_an_address(
                    make(&plan, &$crate::memory_scope("addresses")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_retired_lesson_is_kept_and_not_served() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_retired_lesson_is_kept_and_not_served(
                    make(&plan, &$crate::memory_scope("retired")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_full_audience_refuses_a_revived_lesson() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::a_full_audience_refuses_a_revived_lesson(
                    make(&plan, &$crate::memory_scope("revive-bound")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn retire_takes_the_stored_root_cause() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::retire_takes_the_stored_root_cause(
                    make(&plan, &$crate::memory_scope("stored-root-cause")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_deletes_the_lesson_not_merely_retires_it() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::forget_deletes_the_lesson_not_merely_retires_it(
                    make(&plan, &$crate::memory_scope("forget")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_reaches_only_its_audience_and_frees_its_place() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::forget_reaches_only_its_audience_and_frees_its_place(
                    make(&plan, &$crate::memory_scope("forget-audience")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_takes_the_stored_root_cause() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::forget_takes_the_stored_root_cause(
                    make(&plan, &$crate::memory_scope("forget-stored")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_empty_key_is_refused() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::an_empty_key_is_refused(
                    make(&plan, &$crate::memory_scope("empty-key")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_empty_configured_scope_is_refused() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::an_empty_configured_scope_is_refused(
                    make(&plan, &$crate::memory_scope("")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn sixteen_writers_share_one_audience() {
                $(if !$available() { return; })?
                let plan = LessonPlan::default();
                $crate::lesson_cases::sixteen_writers_share_one_audience(
                    make(&plan, &$crate::memory_scope("writers")).await,
                    plan,
                ).await;
            }
        }
    };
}

/// What one evidence conformance run writes with: the injected scrub and the bounds.
///
/// `EvidencePlan::default()` injects the same scrubber `Plan::default()` does, with the bounds of
/// `EvidenceLimits::default()` except `records_per_scope`, which is 32 so the bound case fills a
/// scope in a few writes instead of thousands.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct EvidencePlan {
    /// The scrub and bounds the `$make` adapter is built with.
    pub settings: EvidenceSettings,
}

impl EvidencePlan {
    /// A plan with `scrubber` and the suite's bounds.
    #[must_use]
    pub fn new(scrubber: Scrubber) -> Self {
        let mut limits = EvidenceLimits::default();
        limits.records_per_scope = 32;
        Self::with_limits(scrubber, limits)
    }

    /// A plan with `scrubber` and other bounds.
    #[must_use]
    pub fn with_limits(scrubber: Scrubber, limits: EvidenceLimits) -> Self {
        Self {
            settings: EvidenceSettings::new(scrubber).with_limits(limits),
        }
    }
}

impl Default for EvidencePlan {
    fn default() -> Self {
        Self::new(Scrubber::new(|text| {
            text.replace(SECRET, REDACTION_MARKER).replace(TOKEN, "")
        }))
    }
}

/// An instant `millisecond` ms after the epoch, so a case controls what `gather(since)` compares.
///
/// # Panics
///
/// When the value is outside the timestamp range.
#[must_use]
pub fn at(millisecond: i64) -> Timestamp {
    Timestamp::from_millisecond(millisecond).expect("a timestamp in range")
}

/// An evidence draft for `root_cause` and `audience` from the L1 scope labelled `l1_scope`: five
/// successes from five runs and three conversations, the last three outcomes successes, first
/// observed at [`at`]`(1_000)` and last at [`at`]`(2_000)`, with a remedy.
#[must_use]
pub fn evidence_draft(audience: &Audience, l1_scope: &str, root_cause: &str) -> EvidenceDraft {
    EvidenceDraft::new(audience.clone(), l1_scope, root_cause, at(1_000), at(2_000))
        .remedy("regenerate the lockfile")
        .counts(5, 0, 5, 3)
        .last_outcomes([Outcome::Success; 3])
}

/// The evidence cases, as plain functions for harnesses that do not use the macro.
pub mod evidence_cases {
    use super::*;

    async fn submit(evidence: &DynEvidence, draft: EvidenceDraft) -> EvidenceRecord {
        evidence
            .submit(draft)
            .await
            .expect("valid evidence is stored")
    }

    /// Evidence comes back as it was written, with the promotion id of its root cause and audience.
    ///
    /// # Panics
    ///
    /// When a field of the stored record differs from the draft's, or `gather` does not return it.
    pub async fn submit_then_gather_round_trips(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("round-trip");
        let sources = [
            EvidenceSource::new("caller:chat-2", None, at(1_900)),
            EvidenceSource::new("caller:chat-1", Some("writer".to_owned()), at(1_000)),
        ];
        let written = submit(
            &evidence,
            evidence_draft(&audience, "scope-a", "the lockfile is stale")
                .counts(7, 2, 6, 4)
                .last_outcomes([Outcome::Failure, Outcome::Success, Outcome::Success])
                .sources(sources.clone()),
        )
        .await;
        assert_eq!(
            written.promotion_id,
            PromotionId::of("the lockfile is stale", &audience)
        );
        assert_eq!(written.l1_scope, "scope-a");
        assert_eq!(written.audience, audience);
        assert_eq!(written.root_cause, "the lockfile is stale");
        assert_eq!(written.remedy, "regenerate the lockfile");
        assert_eq!(
            (
                written.successes,
                written.failures,
                written.runs,
                written.conversations
            ),
            (7, 2, 6, 4)
        );
        assert_eq!(
            written.last_outcomes,
            [Outcome::Failure, Outcome::Success, Outcome::Success],
            "the last outcomes keep their order, newest first"
        );
        assert_eq!(written.sources, sources, "ids as given, newest first");
        assert_eq!(written.first_observed, at(1_000));
        assert_eq!(written.last_observed, at(2_000));
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(gathered, vec![written]);
    }

    /// Two configured scopes on one store never see each other's evidence, whether they submit or
    /// gather, even for one promotion id and one L1 scope label.
    ///
    /// # Panics
    ///
    /// When the second scope gathers the first's evidence, or either overwrites the other's.
    pub async fn two_scopes_never_see_each_other(
        first: DynEvidence,
        second: DynEvidence,
        _plan: EvidencePlan,
    ) {
        let audience = audience("shared-audience");
        submit(
            &first,
            evidence_draft(&audience, "scope-a", "the lockfile is stale"),
        )
        .await;
        assert!(
            second.gather(at(0)).await.unwrap().is_empty(),
            "the second scope saw the first scope's evidence"
        );

        submit(
            &second,
            evidence_draft(&audience, "scope-a", "the lockfile is stale")
                .counts(1, 1, 1, 1)
                .last_outcomes([Outcome::Failure]),
        )
        .await;
        let first_view = first.gather(at(0)).await.unwrap();
        assert_eq!(first_view.len(), 1);
        assert_eq!(
            first_view[0].successes, 5,
            "the second scope's submission replaced the first scope's evidence"
        );
        let second_view = second.gather(at(0)).await.unwrap();
        assert_eq!(second_view.len(), 1);
        assert_eq!(second_view[0].successes, 1);
    }

    /// The same evidence submitted twice is one record, and the second submission's counts win: a
    /// submission is the L1 scope's current evidence, not an increment.
    ///
    /// # Panics
    ///
    /// When a retried submission stores a second record, adds to the first, or is ignored.
    pub async fn the_same_evidence_twice_is_one_record(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("one-key");
        let draft = evidence_draft(&audience, "scope-a", "the worker dies on a large input");
        let first = submit(&evidence, draft.clone()).await;
        let retried = submit(&evidence, draft).await;
        assert_eq!(first.promotion_id, retried.promotion_id);
        assert_eq!(evidence.gather(at(0)).await.unwrap().len(), 1);

        let newer = submit(
            &evidence,
            evidence_draft(&audience, "scope-a", "the worker dies on a large input")
                .remedy("stream the input instead")
                .counts(8, 1, 7, 4)
                .last_outcomes([Outcome::Failure, Outcome::Success, Outcome::Success]),
        )
        .await;
        assert_eq!((newer.successes, newer.failures), (8, 1));
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(gathered.len(), 1, "an update does not open another record");
        assert_eq!(
            (
                gathered[0].successes,
                gathered[0].failures,
                gathered[0].runs,
                gathered[0].conversations
            ),
            (8, 1, 7, 4),
            "the second submission's counts replace the first's, they are not added to them"
        );
        assert_eq!(gathered[0].remedy, "stream the input instead");
        assert_eq!(
            gathered[0].last_outcomes,
            [Outcome::Failure, Outcome::Success, Outcome::Success]
        );
    }

    /// One promotion id from two L1 scope labels is two records, and two spellings of one root
    /// cause meet under one promotion id.
    ///
    /// # Panics
    ///
    /// When the second label replaces the first, or two spellings are two problems.
    pub async fn a_different_l1_scope_is_a_second_record(
        evidence: DynEvidence,
        _plan: EvidencePlan,
    ) {
        let audience = audience("two-labels");
        let a = submit(
            &evidence,
            evidence_draft(&audience, "scope-a", "the lockfile is stale"),
        )
        .await;
        let b = submit(
            &evidence,
            evidence_draft(&audience, "scope-b", "  The  lockfile is\tSTALE ").counts(6, 0, 6, 3),
        )
        .await;
        assert_eq!(
            a.promotion_id, b.promotion_id,
            "two spellings of one root cause meet under one id"
        );
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(gathered.len(), 2, "two L1 scopes are two records");
        let labels: Vec<&str> = gathered.iter().map(|r| r.l1_scope.as_str()).collect();
        assert_eq!(
            labels,
            ["scope-a", "scope-b"],
            "ties order by L1 scope label"
        );
        assert_eq!(gathered[0].successes, 5);
        assert_eq!(gathered[1].successes, 6);

        // The audience is part of the id: another audience's evidence is another problem.
        let other = submit(
            &evidence,
            evidence_draft(
                &Audience::new("other-audience"),
                "scope-a",
                "the lockfile is stale",
            ),
        )
        .await;
        assert_ne!(other.promotion_id, a.promotion_id);
        assert_eq!(evidence.gather(at(0)).await.unwrap().len(), 3);
    }

    /// `gather(since)` keeps the records whose last observation is at or after `since`, and serves
    /// the freshest first.
    ///
    /// # Panics
    ///
    /// When an older record is gathered, the boundary is not inclusive, or the order is unstable.
    pub async fn gather_excludes_older_records(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("since");
        for (label, last) in [("old", 1_000), ("middle", 2_000), ("new", 3_000)] {
            let draft = EvidenceDraft::new(
                audience.clone(),
                label,
                "the tests flake",
                at(500),
                at(last),
            )
            .counts(5, 0, 5, 3);
            submit(&evidence, draft).await;
        }
        let labels = |records: Vec<EvidenceRecord>| -> Vec<String> {
            records.into_iter().map(|record| record.l1_scope).collect()
        };
        assert_eq!(
            labels(evidence.gather(at(0)).await.unwrap()),
            ["new", "middle", "old"],
            "the freshest last observation first"
        );
        assert_eq!(
            labels(evidence.gather(at(2_000)).await.unwrap()),
            ["new", "middle"],
            "a record observed exactly at `since` is kept, an older one is not"
        );
        assert_eq!(
            labels(evidence.gather(at(3_001)).await.unwrap()),
            Vec::<String>::new()
        );
    }

    /// A text is scrubbed before it is stored.
    ///
    /// # Panics
    ///
    /// When the stored text still holds the token the plan scrubs.
    pub async fn a_text_is_scrubbed_before_the_write(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("scrubbed");
        let written = submit(
            &evidence,
            evidence_draft(&audience, "scope-a", &format!("fails with {TOKEN} set"))
                .remedy(format!("retry with {TOKEN} and report")),
        )
        .await;
        assert_eq!(written.root_cause, "fails with  set");
        assert_eq!(written.remedy, "retry with  and report");
        assert_eq!(
            written.promotion_id,
            PromotionId::of("fails with  set", &audience),
            "the id is the hash of the scrubbed root cause"
        );
        assert!(
            !evidence.gather(at(0)).await.unwrap()[0]
                .remedy
                .contains(TOKEN)
        );
    }

    /// A text that still holds the redaction marker after the scrub is refused, and nothing is
    /// stored.
    ///
    /// # Panics
    ///
    /// When the write succeeds, or the refusal stores a record.
    pub async fn a_text_carrying_the_marker_is_refused(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("marker");
        let error = evidence
            .submit(
                evidence_draft(&audience, "scope-a", "the command failed")
                    .remedy(format!("retry with {SECRET}")),
            )
            .await
            .expect_err("a text the scrub marked is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        let error = evidence
            .submit(evidence_draft(
                &audience,
                "scope-a",
                &format!("the command failed with {SECRET}"),
            ))
            .await
            .expect_err("a root cause the scrub marked is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        let error = evidence
            .submit(
                evidence_draft(&audience, "scope-a", "the command failed")
                    .remedy(REDACTION_MARKER.to_owned()),
            )
            .await
            .expect_err("a text that already holds the marker is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        let error = evidence
            .submit(evidence_draft(
                &audience,
                &format!("scope-{REDACTION_MARKER}"),
                "the command failed",
            ))
            .await
            .expect_err("a label that holds the marker is refused");
        assert!(matches!(error, MemoryError::Redacted { .. }), "{error}");
        assert!(
            evidence.gather(at(0)).await.unwrap().is_empty(),
            "a refused write stores nothing"
        );
    }

    /// Evidence refuses a repository, a path, a URL, a host and an e-mail address whatever its
    /// audience (ADR 0081 decision 5), in the root cause and in the remedy, and a refusal stores
    /// nothing.
    ///
    /// # Panics
    ///
    /// When evidence naming an address is stored.
    pub async fn evidence_refuses_an_address(evidence: DynEvidence, _plan: EvidencePlan) {
        let cases = [
            ("repository", "github.com/vymalo/another-adam-rs"),
            ("path", "/etc/passwd"),
            ("URL", "https://example.com/x"),
            ("host", "db.internal:5432"),
            ("e-mail address", "someone@example.com"),
        ];
        let audience = audience("addresses");
        for (index, (what, text)) in cases.iter().enumerate() {
            let error = evidence
                .submit(
                    evidence_draft(&audience, "scope-a", &format!("problem {index}")).remedy(*text),
                )
                .await
                .expect_err("evidence refuses an address in the remedy");
            assert!(
                matches!(error, MemoryError::NamesAddress { what: found, .. } if found == *what),
                "{text:?}: {error}"
            );
            let error = evidence
                .submit(evidence_draft(&audience, "scope-a", text))
                .await
                .expect_err("evidence refuses an address in the root cause");
            assert!(
                matches!(error, MemoryError::NamesAddress { what: found, .. } if found == *what),
                "{text:?}: {error}"
            );
        }
        assert!(
            evidence.gather(at(0)).await.unwrap().is_empty(),
            "the refusals stored nothing"
        );
    }

    /// A text over its bound, and too many last outcomes, are refused; the root cause bound counts
    /// characters.
    ///
    /// # Panics
    ///
    /// When the write succeeds over a bound, or a root cause the bound allows is refused.
    pub async fn a_field_over_the_bound_is_refused(evidence: DynEvidence, plan: EvidencePlan) {
        let audience = audience("field-bound");
        let long = "a".repeat(plan.settings.limits.field_bytes + 1);
        let error = evidence
            .submit(evidence_draft(&audience, "scope-a", "the output is huge").remedy(long))
            .await
            .expect_err("a field over the bound is refused");
        assert!(matches!(error, MemoryError::TooManyBytes { .. }), "{error}");
        let error = evidence
            .submit(
                evidence_draft(&audience, "scope-a", "the output is huge")
                    .counts(9, 0, 9, 9)
                    .last_outcomes(vec![
                        Outcome::Success;
                        plan.settings.limits.last_outcomes + 1
                    ]),
            )
            .await
            .expect_err("too many last outcomes are refused, not truncated");
        assert!(
            matches!(error, MemoryError::TooManyOutcomes { .. }),
            "{error}"
        );
        let long = "é".repeat(plan.settings.limits.root_cause_chars + 1);
        let error = evidence
            .submit(evidence_draft(&audience, "scope-a", &long))
            .await
            .expect_err("a root cause over the bound is refused");
        assert!(matches!(error, MemoryError::TooManyChars { .. }), "{error}");
        let accepted = "é".repeat(plan.settings.limits.root_cause_chars - 1);
        assert!(accepted.len() > plan.settings.limits.root_cause_chars);
        submit(&evidence, evidence_draft(&audience, "scope-a", &accepted)).await;
        assert_eq!(
            evidence.gather(at(0)).await.unwrap().len(),
            1,
            "only the accepted record is stored"
        );
    }

    /// A scope that holds its limit refuses a new record and keeps every record it has; replacing
    /// a stored record still works.
    ///
    /// # Panics
    ///
    /// When the bound is not enforced, a record is evicted, or a replacement is refused.
    pub async fn a_full_scope_refuses_another_record(evidence: DynEvidence, plan: EvidencePlan) {
        let audience = audience("scope-bound");
        let limit = plan.settings.limits.records_per_scope;
        for i in 0..limit {
            submit(
                &evidence,
                evidence_draft(&audience, &format!("scope-{i:03}"), "the tests flake"),
            )
            .await;
        }
        let error = evidence
            .submit(evidence_draft(
                &audience,
                "scope-one-too-many",
                "the tests flake",
            ))
            .await
            .expect_err("a full scope refuses a new record");
        assert!(matches!(error, MemoryError::EvidenceFull { .. }), "{error}");
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(gathered.len(), limit, "a refusal evicts nothing");
        assert!(
            gathered.iter().any(|record| record.l1_scope == "scope-000"),
            "the oldest record is still there"
        );
        let replaced = submit(
            &evidence,
            evidence_draft(&audience, "scope-000", "the tests flake").counts(9, 0, 9, 9),
        )
        .await;
        assert_eq!(
            replaced.successes, 9,
            "a full scope still replaces a record"
        );
        assert_eq!(evidence.gather(at(0)).await.unwrap().len(), limit);
    }

    /// Counts and times that contradict each other are refused.
    ///
    /// # Panics
    ///
    /// When contradictory evidence is stored.
    pub async fn inconsistent_evidence_is_refused(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("inconsistent");
        let base = || evidence_draft(&audience, "scope-a", "the tests flake");
        let drafts = [
            (
                "no observed attempt",
                base().counts(0, 0, 0, 0).last_outcomes([]),
            ),
            (
                "more runs than attempts",
                base().counts(1, 1, 3, 1).last_outcomes([]),
            ),
            (
                "more conversations than attempts",
                base().counts(1, 1, 1, 3).last_outcomes([]),
            ),
            ("no run", base().counts(2, 0, 0, 1).last_outcomes([])),
            (
                "more last outcomes than attempts",
                base()
                    .counts(1, 0, 1, 1)
                    .last_outcomes([Outcome::Success; 2]),
            ),
            ("last before first", {
                let mut draft = base();
                draft.last_observed = at(500);
                draft
            }),
        ];
        for (what, draft) in drafts {
            let error = evidence
                .submit(draft)
                .await
                .expect_err("contradictory evidence is refused");
            assert!(
                matches!(error, MemoryError::InconsistentEvidence { .. }),
                "{what}: {error}"
            );
        }
        assert!(evidence.gather(at(0)).await.unwrap().is_empty());
    }

    /// An empty audience, L1 scope label or root cause is refused before anything is stored.
    ///
    /// # Panics
    ///
    /// When an empty key is stored.
    pub async fn an_empty_key_is_refused(evidence: DynEvidence, _plan: EvidencePlan) {
        let audience = audience("empty-key");
        let cases = [
            (
                "audience",
                evidence_draft(&Audience::new(""), "scope-a", "a problem"),
            ),
            (
                "evidence l1 scope",
                evidence_draft(&audience, " ", "a problem"),
            ),
            ("root cause", evidence_draft(&audience, "scope-a", "  ")),
        ];
        for (field, draft) in cases {
            let error = evidence
                .submit(draft)
                .await
                .expect_err("an empty key is refused");
            assert!(
                matches!(error, MemoryError::EmptyField { field: found } if found == field),
                "{field}: {error}"
            );
        }
        assert!(evidence.gather(at(0)).await.unwrap().is_empty());
        let error = evidence
            .forget(&Audience::new(""), "a problem")
            .await
            .expect_err("an empty audience is refused");
        assert!(
            matches!(error, MemoryError::EmptyField { field: "audience" }),
            "{error}"
        );
    }

    /// An adapter built with an empty configured scope refuses `submit`, `gather` and `forget`.
    ///
    /// # Panics
    ///
    /// When an empty configured scope is served instead of refused.
    pub async fn an_empty_configured_scope_is_refused(evidence: DynEvidence, _plan: EvidencePlan) {
        let refused = |error: MemoryError| {
            assert!(
                matches!(
                    error,
                    MemoryError::EmptyField {
                        field: "memory scope"
                    }
                ),
                "{error}"
            );
        };
        refused(
            evidence
                .submit(evidence_draft(
                    &audience("empty-scope"),
                    "scope-a",
                    "a problem",
                ))
                .await
                .expect_err("submit refuses an empty scope"),
        );
        refused(
            evidence
                .gather(at(0))
                .await
                .expect_err("gather refuses an empty scope"),
        );
        refused(
            evidence
                .forget(&audience("empty-scope"), "a problem")
                .await
                .expect_err("forget refuses an empty scope"),
        );
    }

    /// `forget` deletes every record of a problem, from every L1 scope, and leaves a tombstone: a
    /// later submission for it is accepted and dropped, so the problem never comes back, and a
    /// problem with no record is tombstoned too. Other problems are untouched.
    ///
    /// # Panics
    ///
    /// When a forgotten problem is gathered, a submission after the forget brings it back, or
    /// another problem is forgotten with it.
    pub async fn forget_deletes_the_records_and_leaves_a_tombstone(
        evidence: DynEvidence,
        _plan: EvidencePlan,
    ) {
        let audience = audience("forget");
        submit(
            &evidence,
            evidence_draft(&audience, "scope-a", "the forgotten problem"),
        )
        .await;
        submit(
            &evidence,
            evidence_draft(&audience, "scope-b", "the forgotten problem"),
        )
        .await;
        submit(
            &evidence,
            evidence_draft(&audience, "scope-a", "the kept problem"),
        )
        .await;

        assert!(
            evidence
                .forget(&audience, "the forgotten problem")
                .await
                .expect("a problem the scope holds is forgotten"),
            "forget says a record was deleted"
        );
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(gathered.len(), 1, "{gathered:?}");
        assert_eq!(gathered[0].root_cause, "the kept problem");

        // A later submission, from a scope that never filed one, is accepted and dropped.
        let accepted = evidence
            .submit(evidence_draft(
                &audience,
                "scope-c",
                "the forgotten problem",
            ))
            .await
            .expect("a pass never fails over a forgotten problem");
        assert_eq!(accepted.root_cause, "the forgotten problem");
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(
            gathered.len(),
            1,
            "a submission after the forget brought the problem back: {gathered:?}"
        );
        assert!(
            !evidence
                .forget(&audience, "the forgotten problem")
                .await
                .expect("forgetting twice is not an error"),
            "a second forget deletes nothing"
        );

        // A problem with no record is tombstoned all the same.
        assert!(
            !evidence
                .forget(&audience, "a problem not yet seen")
                .await
                .unwrap()
        );
        evidence
            .submit(evidence_draft(
                &audience,
                "scope-a",
                "a problem not yet seen",
            ))
            .await
            .expect("accepted and dropped");
        assert_eq!(evidence.gather(at(0)).await.unwrap().len(), 1);
    }

    /// `forget` reaches the audience it is given and no other, takes the root cause as the pass
    /// reads it (the promotion id normalises case and spacing), and frees its places in a full
    /// scope. A tombstone takes no place.
    ///
    /// # Panics
    ///
    /// When another audience's problem is forgotten, or a forgotten record keeps its place.
    pub async fn forget_reaches_only_its_audience_and_frees_its_places(
        evidence: DynEvidence,
        plan: EvidencePlan,
    ) {
        let (first, second) = (audience("forget-first"), audience("forget-second"));
        submit(
            &evidence,
            evidence_draft(&first, "scope-a", "the shared problem"),
        )
        .await;
        submit(
            &evidence,
            evidence_draft(&second, "scope-a", "the shared problem"),
        )
        .await;
        assert!(
            evidence
                .forget(&first, "The  shared problem")
                .await
                .expect("the promotion id normalises the root cause"),
        );
        let gathered = evidence.gather(at(0)).await.unwrap();
        assert_eq!(gathered.len(), 1);
        assert_eq!(
            gathered[0].audience, second,
            "the other audience's record stays"
        );
        assert!(
            !evidence.forget(&first, "the shared problem").await.unwrap(),
            "nothing of the first audience is left"
        );
        assert!(
            evidence
                .forget(&second, "the shared problem")
                .await
                .expect("the second audience forgets its own")
        );
        assert!(evidence.gather(at(0)).await.unwrap().is_empty());

        // Forgetting frees places: fill the scope, forget one problem, and one more fits.
        let full = audience("forget-bound");
        let limit = plan.settings.limits.records_per_scope;
        for i in 0..limit {
            submit(
                &evidence,
                evidence_draft(&full, &format!("scope-{i:03}"), &format!("problem {i}")),
            )
            .await;
        }
        let error = evidence
            .submit(evidence_draft(&full, "scope-extra", "one problem too many"))
            .await
            .expect_err("a full scope refuses a new record");
        assert!(matches!(error, MemoryError::EvidenceFull { .. }), "{error}");
        assert!(evidence.forget(&full, "problem 0").await.unwrap());
        submit(
            &evidence,
            evidence_draft(&full, "scope-extra", "one problem too many"),
        )
        .await;
    }

    /// Two configured scopes on one store never forget each other's problems: a tombstone of one
    /// scope drops nothing of the other.
    ///
    /// # Panics
    ///
    /// When the second scope's record is deleted or dropped by the first scope's forget.
    pub async fn forget_never_reaches_another_scope(
        first: DynEvidence,
        second: DynEvidence,
        _plan: EvidencePlan,
    ) {
        let audience = audience("forget-scopes");
        submit(
            &first,
            evidence_draft(&audience, "scope-a", "the shared problem"),
        )
        .await;
        submit(
            &second,
            evidence_draft(&audience, "scope-a", "the shared problem"),
        )
        .await;
        assert!(first.forget(&audience, "the shared problem").await.unwrap());
        assert!(first.gather(at(0)).await.unwrap().is_empty());
        assert_eq!(
            second.gather(at(0)).await.unwrap().len(),
            1,
            "the first scope's forget deleted the second scope's record"
        );
        submit(
            &second,
            evidence_draft(&audience, "scope-b", "the shared problem"),
        )
        .await;
        assert_eq!(
            second.gather(at(0)).await.unwrap().len(),
            2,
            "the first scope's tombstone dropped the second scope's submission"
        );
    }

    /// Sixteen writers on one scope leave sixteen records: the port is `Send + Sync`.
    ///
    /// # Panics
    ///
    /// When a writer fails or a record is lost.
    pub async fn sixteen_writers_share_one_scope(evidence: DynEvidence, plan: EvidencePlan) {
        // The workers scale; the rounds do not: a store holds one scope, which the plan bounds, so a second round
        // would meet `EvidenceFull` (the races of `evidence_races!` hold that bound under writers).
        let bound = plan.settings.limits.records_per_scope;
        let workers = crate::Load::smoke(16).workers.min(bound);
        let audience = std::sync::Arc::new(audience("writers"));
        let mut writers = Vec::new();
        for i in 0..workers {
            let evidence = std::sync::Arc::clone(&evidence);
            let audience = std::sync::Arc::clone(&audience);
            writers.push(tokio::spawn(async move {
                evidence
                    .submit(evidence_draft(
                        &audience,
                        &format!("scope-{i:02}"),
                        "the tests flake",
                    ))
                    .await
                    .expect("a writer's submission is stored");
            }));
        }
        for writer in writers {
            writer.await.expect("a writer task does not panic");
        }
        assert_eq!(
            evidence.gather(at(0)).await.unwrap().len(),
            workers,
            "every writer's record is there"
        );
    }
}

/// Write the evidence conformance cases of ADR 0093 decision 3 into a `mod evidence_conformance` of
/// the crate that calls it, for the evidence `$make` builds from an [`EvidencePlan`] and a
/// [`MemoryScope`].
///
/// `$make` is a path to an `async fn(&EvidencePlan, &MemoryScope) -> DynEvidence`; in a test file
/// of a crate, that is `crate::make`. The macro calls it with two scopes for
/// [`evidence_cases::two_scopes_never_see_each_other`], so an adapter whose instances share one
/// database must build both against it. Each case is a `#[tokio::test(flavor = "multi_thread")]`,
/// so the calling crate needs `tokio` with `macros` and `rt-multi-thread` as a dev-dependency.
///
/// The second argument, `$available`, is optional: a path to a `fn() -> bool` (sync) whose `false`
/// skips every test of the suite, as for [`memory_conformance!`].
///
/// ```ignore
/// adam_memory_testkit::evidence_conformance!(crate::make);
/// ```
#[macro_export]
macro_rules! evidence_conformance {
    ($make:path $(, $available:path)?) => {
        #[allow(missing_docs)]
        mod evidence_conformance {
            use super::*;
            use $crate::{EvidencePlan, MemoryScope};

            async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> $crate::DynEvidence {
                $make(plan, scope).await
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn submit_then_gather_round_trips() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::submit_then_gather_round_trips(
                    make(&plan, &$crate::memory_scope("ev-round-trip")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn the_same_evidence_twice_is_one_record() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::the_same_evidence_twice_is_one_record(
                    make(&plan, &$crate::memory_scope("ev-one-key")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_different_l1_scope_is_a_second_record() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::a_different_l1_scope_is_a_second_record(
                    make(&plan, &$crate::memory_scope("ev-two-labels")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn gather_excludes_older_records() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::gather_excludes_older_records(
                    make(&plan, &$crate::memory_scope("ev-since")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_text_is_scrubbed_before_the_write() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::a_text_is_scrubbed_before_the_write(
                    make(&plan, &$crate::memory_scope("ev-scrubbed")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_text_carrying_the_marker_is_refused() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::a_text_carrying_the_marker_is_refused(
                    make(&plan, &$crate::memory_scope("ev-marker")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn evidence_refuses_an_address() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::evidence_refuses_an_address(
                    make(&plan, &$crate::memory_scope("ev-addresses")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_field_over_the_bound_is_refused() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::a_field_over_the_bound_is_refused(
                    make(&plan, &$crate::memory_scope("ev-field-bound")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_full_scope_refuses_another_record() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::a_full_scope_refuses_another_record(
                    make(&plan, &$crate::memory_scope("ev-scope-bound")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn inconsistent_evidence_is_refused() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::inconsistent_evidence_is_refused(
                    make(&plan, &$crate::memory_scope("ev-inconsistent")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_empty_key_is_refused() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::an_empty_key_is_refused(
                    make(&plan, &$crate::memory_scope("ev-empty-key")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn an_empty_configured_scope_is_refused() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::an_empty_configured_scope_is_refused(
                    make(&plan, &$crate::memory_scope("")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn sixteen_writers_share_one_scope() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::sixteen_writers_share_one_scope(
                    make(&plan, &$crate::memory_scope("ev-writers")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_deletes_the_records_and_leaves_a_tombstone() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::forget_deletes_the_records_and_leaves_a_tombstone(
                    make(&plan, &$crate::memory_scope("ev-forget")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_reaches_only_its_audience_and_frees_its_places() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::forget_reaches_only_its_audience_and_frees_its_places(
                    make(&plan, &$crate::memory_scope("ev-forget-audience")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_never_reaches_another_scope() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::forget_never_reaches_another_scope(
                    make(&plan, &$crate::memory_scope("ev-forget-scope-a")).await,
                    make(&plan, &$crate::memory_scope("ev-forget-scope-b")).await,
                    plan,
                ).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn two_scopes_never_see_each_other() {
                $(if !$available() { return; })?
                let plan = EvidencePlan::default();
                $crate::evidence_cases::two_scopes_never_see_each_other(
                    make(&plan, &$crate::memory_scope("ev-scope-a")).await,
                    make(&plan, &$crate::memory_scope("ev-scope-b")).await,
                    plan,
                ).await;
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::doubles::{CursorBlindSiMemory, DeafToForgettingSiMemory};
    use adam_memory::{
        InProcessEvidence, InProcessEvidenceStore, InProcessLessonStore, InProcessMemory,
        InProcessSiMemory,
    };

    use super::*;

    #[tokio::test]
    async fn the_reference_passes_the_cases_the_doubles_fail() {
        let plan = Plan::default();
        let reference: DynSiMemory = Arc::new(InProcessSiMemory::new(plan.settings.clone()));
        cases::recall_answers_only_its_scope(reference, plan).await;
        let plan = Plan::default();
        let reference: DynSiMemory = Arc::new(InProcessSiMemory::new(plan.settings.clone()));
        cases::a_record_lands_once_for_one_key(reference, plan).await;
    }

    #[tokio::test]
    async fn a_scope_blind_double_fails_the_suite() {
        let plan = Plan::default();
        let double: DynSiMemory = Arc::new(doubles::ScopeBlindSiMemory::new(plan.settings.clone()));
        let failed =
            tokio::spawn(async move { cases::recall_answers_only_its_scope(double, plan).await })
                .await
                .is_err();
        assert!(
            failed,
            "the suite accepted a double that answers another scope"
        );
    }

    #[tokio::test]
    async fn a_double_writer_fails_the_suite() {
        let plan = Plan::default();
        let double: DynSiMemory =
            Arc::new(doubles::DoubleWritingSiMemory::new(plan.settings.clone()));
        let failed =
            tokio::spawn(async move { cases::a_record_lands_once_for_one_key(double, plan).await })
                .await
                .is_err();
        assert!(
            failed,
            "the suite accepted a double that writes twice for one key"
        );
    }

    #[tokio::test]
    async fn the_l2_reference_passes_the_two_scope_case() {
        let plan = LessonPlan::default();
        let store = InProcessLessonStore::new();
        let first: DynMemory = Arc::new(InProcessMemory::shared(
            plan.settings.clone(),
            memory_scope("scope-a"),
            store.clone(),
        ));
        let second: DynMemory = Arc::new(InProcessMemory::shared(
            plan.settings.clone(),
            memory_scope("scope-b"),
            store,
        ));
        lesson_cases::two_scopes_never_see_each_other(first, second, plan).await;
    }

    #[tokio::test]
    async fn a_scope_blind_l2_double_fails_the_two_scope_case() {
        let plan = LessonPlan::default();
        let store = InProcessLessonStore::new();
        let first: DynMemory = Arc::new(doubles::ScopeBlindMemory::new(
            plan.settings.clone(),
            store.clone(),
        ));
        let second: DynMemory =
            Arc::new(doubles::ScopeBlindMemory::new(plan.settings.clone(), store));
        let failed = tokio::spawn(async move {
            lesson_cases::two_scopes_never_see_each_other(first, second, plan).await
        })
        .await
        .is_err();
        assert!(
            failed,
            "the suite accepted a double that ignores its configured scope"
        );
    }

    #[tokio::test]
    async fn the_references_pass_the_forget_cases() {
        let plan = Plan::default();
        let reference: DynSiMemory = Arc::new(InProcessSiMemory::new(plan.settings.clone()));
        cases::forget_deletes_the_problem_and_only_that_one(reference.clone(), Plan::default())
            .await;
        cases::forget_reaches_only_its_scope(reference, Plan::default()).await;
        let reference: DynSiMemory = Arc::new(InProcessSiMemory::new(plan.settings.clone()));
        cases::forget_takes_the_stored_root_cause_and_frees_its_place(reference, plan).await;

        let plan = LessonPlan::default();
        let new = |name: &str| -> DynMemory {
            Arc::new(InProcessMemory::new(
                LessonPlan::default().settings,
                memory_scope(name),
            ))
        };
        lesson_cases::forget_deletes_the_lesson_not_merely_retires_it(new("a"), plan.clone()).await;
        lesson_cases::forget_reaches_only_its_audience_and_frees_its_place(new("b"), plan.clone())
            .await;
        lesson_cases::forget_takes_the_stored_root_cause(new("c"), plan).await;
    }

    async fn rejects_copy<S, F, Fut>(double: fn(Settings) -> S, case: F) -> bool
    where
        S: SiMemory,
        F: FnOnce(Copies, Plan) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let plan = Plan::default();
        let copy = || -> DynSiMemory { Arc::new(double(plan.settings.clone())) };
        let copies = [copy(), copy(), copy()];
        tokio::spawn(case(copies, plan)).await.is_err()
    }

    #[tokio::test]
    async fn a_copy_that_is_deaf_to_forgetting_fails_the_forget_case() {
        let case = copy_cases::a_forget_on_one_copy_hides_it_on_every_other;
        assert!(rejects_copy(DeafToForgettingSiMemory::new, case).await);
        assert!(!rejects_copy(InProcessSiMemory::new, case).await);
        let random = copy_cases::any_order_of_work_converges;
        assert!(rejects_copy(DeafToForgettingSiMemory::new, random).await);
    }

    #[tokio::test]
    async fn a_copy_that_is_blind_to_cursors_fails_the_cursor_case() {
        let case = copy_cases::changes_tell_what_is_new_since_the_cursor;
        assert!(rejects_copy(CursorBlindSiMemory::new, case).await);
        assert!(!rejects_copy(InProcessSiMemory::new, case).await);
    }

    #[tokio::test]
    async fn the_evidence_reference_passes_the_forget_cases() {
        let store = InProcessEvidenceStore::new();
        let new = |name: &str| -> DynEvidence {
            Arc::new(InProcessEvidence::shared(
                EvidencePlan::default().settings,
                memory_scope(name),
                store.clone(),
            ))
        };
        let plan = EvidencePlan::default;
        evidence_cases::forget_deletes_the_records_and_leaves_a_tombstone(new("a"), plan()).await;
        evidence_cases::forget_reaches_only_its_audience_and_frees_its_places(new("b"), plan())
            .await;
        evidence_cases::forget_never_reaches_another_scope(new("c"), new("d"), plan()).await;
    }

    #[tokio::test]
    async fn an_evidence_forget_without_a_tombstone_fails_the_suite() {
        let plan = EvidencePlan::default();
        let double: DynEvidence = Arc::new(doubles::UntombstonedEvidence::new(
            plan.settings.clone(),
            memory_scope("untombstoned"),
        ));
        let failed = tokio::spawn(async move {
            evidence_cases::forget_deletes_the_records_and_leaves_a_tombstone(double, plan).await
        })
        .await
        .is_err();
        assert!(
            failed,
            "the suite accepted a forget that leaves no tombstone"
        );
    }

    #[tokio::test]
    async fn an_l1_forget_that_ignores_the_scope_fails_the_suite() {
        let plan = Plan::default();
        let double: DynSiMemory =
            Arc::new(doubles::ForgetAnyScopeSiMemory::new(plan.settings.clone()));
        let failed =
            tokio::spawn(async move { cases::forget_reaches_only_its_scope(double, plan).await })
                .await
                .is_err();
        assert!(
            failed,
            "the suite accepted a forget that deletes in every scope"
        );
    }

    #[tokio::test]
    async fn an_l2_forget_that_only_retires_fails_the_suite() {
        let plan = LessonPlan::default();
        let double: DynMemory = Arc::new(doubles::RetiringForgetMemory::new(plan.settings.clone()));
        let failed = tokio::spawn(async move {
            lesson_cases::forget_deletes_the_lesson_not_merely_retires_it(double, plan).await
        })
        .await
        .is_err();
        assert!(failed, "the suite accepted a forget that keeps the lesson");
    }

    #[tokio::test]
    async fn a_double_writing_l2_double_fails_the_key_case() {
        let plan = LessonPlan::default();
        let double: DynMemory = Arc::new(doubles::DoubleWritingMemory::new(plan.settings.clone()));
        let failed = tokio::spawn(async move {
            lesson_cases::a_record_lands_once_for_one_key(double, plan).await
        })
        .await
        .is_err();
        assert!(
            failed,
            "the suite accepted a double that writes twice for one key"
        );
    }

    /// Run `case` against `double` in its own task: a failed assertion panics the task, which the
    /// join reports.
    async fn rejects<F, Fut>(double: DynSiMemory, case: F) -> bool
    where
        F: FnOnce(DynSiMemory, Plan) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(case(double, Plan::default())).await.is_err()
    }

    #[tokio::test]
    async fn the_reference_passes_the_observation_cases_the_doubles_fail() {
        let reference =
            || -> DynSiMemory { Arc::new(InProcessSiMemory::new(Plan::default().settings)) };
        cases::an_observation_finds_its_problem_by_the_attempt(reference(), Plan::default()).await;
        cases::an_attempt_the_scope_does_not_hold_is_not_found(reference(), Plan::default()).await;
        cases::a_second_observation_is_ignored(reference(), Plan::default()).await;
        cases::an_observation_is_stamped_once(reference(), Plan::default()).await;
    }

    #[tokio::test]
    async fn an_attempt_blind_double_fails_the_by_attempt_cases() {
        let settings = Plan::default().settings;
        let double =
            || -> DynSiMemory { Arc::new(doubles::AttemptBlindSiMemory::new(settings.clone())) };
        assert!(
            rejects(
                double(),
                cases::an_observation_finds_its_problem_by_the_attempt
            )
            .await,
            "the suite accepted a double that stamps another attempt than the one named"
        );
        assert!(
            rejects(
                double(),
                cases::an_attempt_the_scope_does_not_hold_is_not_found
            )
            .await,
            "the suite accepted a double that never answers AttemptNotFound"
        );
    }

    #[tokio::test]
    async fn a_restamping_double_fails_the_second_observation_case() {
        let double: DynSiMemory =
            Arc::new(doubles::RestampingSiMemory::new(Plan::default().settings));
        assert!(
            rejects(double, cases::a_second_observation_is_ignored).await,
            "the suite accepted a double that stamps an attempt twice"
        );
    }
    /// Run an evidence `case` against `double` in its own task: a failed assertion panics the task.
    async fn rejects_evidence<F, Fut>(double: DynEvidence, case: F) -> bool
    where
        F: FnOnce(DynEvidence, EvidencePlan) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(case(double, EvidencePlan::default()))
            .await
            .is_err()
    }

    #[tokio::test]
    async fn the_evidence_reference_passes_the_cases_the_doubles_fail() {
        let plan = EvidencePlan::default();
        let store = InProcessEvidenceStore::new();
        let first: DynEvidence = Arc::new(InProcessEvidence::shared(
            plan.settings.clone(),
            memory_scope("scope-a"),
            store.clone(),
        ));
        let second: DynEvidence = Arc::new(InProcessEvidence::shared(
            plan.settings.clone(),
            memory_scope("scope-b"),
            store,
        ));
        evidence_cases::two_scopes_never_see_each_other(first, second, plan).await;
        let reference = || -> DynEvidence {
            Arc::new(InProcessEvidence::new(
                EvidencePlan::default().settings,
                memory_scope("reference"),
            ))
        };
        evidence_cases::the_same_evidence_twice_is_one_record(reference(), EvidencePlan::default())
            .await;
        evidence_cases::gather_excludes_older_records(reference(), EvidencePlan::default()).await;
        evidence_cases::a_full_scope_refuses_another_record(reference(), EvidencePlan::default())
            .await;
    }

    #[tokio::test]
    async fn a_scope_blind_evidence_double_fails_the_two_scope_case() {
        let plan = EvidencePlan::default();
        let store = InProcessEvidenceStore::new();
        let first: DynEvidence = Arc::new(doubles::ScopeBlindEvidence::new(
            plan.settings.clone(),
            store.clone(),
        ));
        let second: DynEvidence = Arc::new(doubles::ScopeBlindEvidence::new(
            plan.settings.clone(),
            store,
        ));
        let failed = tokio::spawn(async move {
            evidence_cases::two_scopes_never_see_each_other(first, second, plan).await
        })
        .await
        .is_err();
        assert!(
            failed,
            "the suite accepted a double that ignores its configured scope"
        );
    }

    #[tokio::test]
    async fn an_appending_evidence_double_fails_the_upsert_case() {
        let double: DynEvidence = Arc::new(doubles::AppendingEvidence::new(
            EvidencePlan::default().settings,
            memory_scope("appending"),
        ));
        assert!(
            rejects_evidence(
                double,
                evidence_cases::the_same_evidence_twice_is_one_record
            )
            .await,
            "the suite accepted a double that appends instead of upserting"
        );
    }

    #[tokio::test]
    async fn a_since_blind_evidence_double_fails_the_since_case() {
        let double: DynEvidence = Arc::new(doubles::SinceBlindEvidence::new(
            EvidencePlan::default().settings,
            memory_scope("since-blind"),
        ));
        assert!(
            rejects_evidence(double, evidence_cases::gather_excludes_older_records).await,
            "the suite accepted a double that gathers records older than `since`"
        );
    }

    #[tokio::test]
    async fn an_evicting_evidence_double_fails_the_bound_case() {
        let double: DynEvidence = Arc::new(doubles::EvictingEvidence::new(
            EvidencePlan::default().settings,
            memory_scope("evicting"),
        ));
        assert!(
            rejects_evidence(double, evidence_cases::a_full_scope_refuses_another_record).await,
            "the suite accepted a double that evicts instead of refusing"
        );
    }
}

#[cfg(test)]
mod promotion_tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    #[test]
    fn the_reference_rule_passes_the_sync_cases() {
        let rule = Rule::reference;
        promotion_cases::the_default_policy_matches_adr_0081();
        promotion_cases::exactly_at_each_threshold_is_a_candidate(rule());
        promotion_cases::one_l1_scope_alone_is_never_a_candidate(rule());
        promotion_cases::the_same_evidence_twice_is_one_candidate(rule());
        promotion_cases::a_failure_among_the_last_three_blocks_it(rule());
        promotion_cases::a_lesson_never_widens(rule());
    }

    fn rejects(case: fn(Rule), double: Rule) -> bool {
        catch_unwind(AssertUnwindSafe(|| case(double))).is_err()
    }

    #[test]
    fn a_failure_blind_rule_fails_the_last_three_case() {
        assert!(rejects(
            promotion_cases::a_failure_among_the_last_three_blocks_it,
            rule_doubles::failure_blind()
        ));
    }

    #[test]
    fn a_window_blind_rule_fails_the_window_case() {
        assert!(rejects(
            promotion_cases::evidence_outside_the_window_counts_for_nothing,
            rule_doubles::window_blind()
        ));
    }

    #[test]
    fn a_double_counting_rule_fails_the_twice_case_and_a_lone_scope_counted_twice_fails_the_lone_case()
     {
        assert!(rejects(
            promotion_cases::the_same_evidence_twice_is_one_candidate,
            rule_doubles::double_counting()
        ));
        assert!(rejects(
            promotion_cases::one_l1_scope_alone_is_never_a_candidate,
            rule_doubles::lone_scope_counted_twice()
        ));
    }

    #[test]
    fn a_widening_rule_fails_the_audience_case() {
        assert!(rejects(
            promotion_cases::a_lesson_never_widens,
            rule_doubles::widening()
        ));
    }

    #[test]
    fn a_lesson_blind_rule_fails_the_lesson_case() {
        assert!(rejects(
            promotion_cases::an_active_lesson_with_the_key_blocks_it,
            rule_doubles::lesson_blind()
        ));
    }

    #[test]
    fn a_sources_blind_rule_fails_the_chats_case() {
        assert!(rejects(
            promotion_cases::where_chats_are_the_sources_one_chat_alone_is_never_a_candidate,
            rule_doubles::sources_blind()
        ));
    }

    #[test]
    fn a_score_blind_rule_fails_the_custom_score_cases() {
        for case in [
            promotion_cases::a_custom_score_decides_the_confidence_test,
            promotion_cases::a_score_outside_zero_to_one_fails_closed,
        ] {
            assert!(rejects(case, rule_doubles::score_blind()));
        }
    }

    #[test]
    fn a_threshold_blind_rule_fails_every_below_case() {
        for case in [
            promotion_cases::below_the_runs_threshold_is_not_a_candidate,
            promotion_cases::below_the_conversations_threshold_is_not_a_candidate,
            promotion_cases::below_the_successes_threshold_is_not_a_candidate,
            promotion_cases::below_the_wilson_threshold_is_not_a_candidate,
        ] {
            assert!(rejects(case, rule_doubles::threshold_blind()));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_window_blind_evidence_rule_fails_the_evidence_window_case() {
        let failed = tokio::spawn(
            promotion_cases::evidence_counts_the_observed_attempts_in_the_window(
                rule_doubles::window_blind_evidence(),
            ),
        )
        .await
        .is_err();
        assert!(failed);
    }
}

#[cfg(test)]
mod reviewer_tests {
    use super::*;
    use adam_memory::{
        InProcessMemory, LessonSettings, LessonState, Memory, MemoryScope, PromotionPolicy,
        Reviewer, Scrubber, candidates, lesson_draft,
    };

    fn candidates_found() -> Vec<adam_memory::Candidate> {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let root = "the lockfile was stale";
        let records = [
            record(&a, "l1-a", root, (3, 0, 3, 2), &clean, 1),
            record(&a, "l1-b", root, (3, 0, 2, 1), &clean, 2),
        ];
        candidates(&records, &[], &PromotionPolicy::default(), promotion_now())
    }

    fn memory() -> InProcessMemory {
        InProcessMemory::new(
            LessonSettings::new(Scrubber::new(|text| text.to_owned())),
            MemoryScope::new("release-1"),
        )
    }

    /// Review every candidate and record the approved ones, as the pass will.
    async fn pass(
        reviewer: &dyn Reviewer,
        memory: &InProcessMemory,
    ) -> Result<usize, adam_memory::ReviewError> {
        let mut recorded = 0;
        for candidate in candidates_found() {
            let verdict = reviewer.review(&candidate).await?;
            if let Some(draft) = lesson_draft(&candidate, &verdict, "test-reviewer") {
                memory.record(draft).await.expect("a valid draft");
                recorded += 1;
            }
        }
        Ok(recorded)
    }

    #[tokio::test]
    async fn a_rejected_candidate_is_never_recorded() {
        assert_eq!(candidates_found().len(), 1);
        let memory = memory();
        assert_eq!(pass(&RejectAll::default(), &memory).await.unwrap(), 0);
        assert!(
            memory
                .recall(&audience("adam-coder"))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn an_approved_candidate_is_one_active_lesson() {
        let memory = memory();
        assert_eq!(pass(&ApproveAll::default(), &memory).await.unwrap(), 1);
        // A retried pass is one lesson.
        assert_eq!(pass(&ApproveAll::default(), &memory).await.unwrap(), 1);
        let lessons = memory.recall(&audience("adam-coder")).await.unwrap();
        assert_eq!(lessons.len(), 1);
        assert_eq!(lessons[0].state, LessonState::Active);
        assert_eq!(lessons[0].provenance.sources, ["l1-a", "l1-b"]);
        assert_eq!(lessons[0].provenance.review, "test-reviewer");
    }

    #[tokio::test]
    async fn a_reviewer_error_carries_a_class_and_records_nothing() {
        let memory = memory();
        let error = pass(&UnreachableReviewer, &memory).await.unwrap_err();
        assert_eq!(error.class(), ErrorClass::Transient);
        assert!(error.class().is_retryable());
        assert!(
            memory
                .recall(&audience("adam-coder"))
                .await
                .unwrap()
                .is_empty()
        );
    }

    reviewer_conformance!(approve, unreachable);

    fn approve() -> adam_memory::DynReviewer {
        std::sync::Arc::new(ApproveAll::default())
    }

    fn unreachable() -> adam_memory::DynReviewer {
        std::sync::Arc::new(UnreachableReviewer)
    }

    mod reject_all_conforms {
        use super::*;
        fn approve() -> adam_memory::DynReviewer {
            std::sync::Arc::new(RejectAll::default())
        }
        reviewer_conformance!(approve);
    }

    async fn rejects<F, Fut>(case: F, double: impl Reviewer) -> bool
    where
        F: FnOnce(adam_memory::DynReviewer) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(case(std::sync::Arc::new(double)))
            .await
            .is_err()
    }

    #[tokio::test]
    async fn a_blank_reason_fails_the_reason_case() {
        assert!(
            rejects(
                |r| async move { reviewer_cases::a_verdict_always_has_a_bounded_reason(&*r).await },
                reviewer_doubles::BlankReasonReviewer
            )
            .await
        );
    }

    #[tokio::test]
    async fn hidden_state_fails_the_twice_case() {
        assert!(
            rejects(
                |r| async move {
                    reviewer_cases::the_same_candidate_twice_is_reviewed_independently(&*r).await;
                },
                reviewer_doubles::OneShotReviewer::default()
            )
            .await
        );
    }

    #[tokio::test]
    async fn a_reject_for_unreachable_and_a_wrong_class_fail_the_unreachable_case() {
        for double in [
            std::sync::Arc::new(reviewer_doubles::RejectsWhenUnreachable)
                as adam_memory::DynReviewer,
            std::sync::Arc::new(reviewer_doubles::UnreachableAsInvalid),
        ] {
            let failed = tokio::spawn(async move {
                reviewer_cases::an_unreachable_reviewer_is_a_transient_error(&*double).await;
            })
            .await
            .is_err();
            assert!(failed);
        }
    }

    #[tokio::test]
    async fn the_test_reviewers_pass_the_cases_they_can() {
        reviewer_cases::a_verdict_always_has_a_bounded_reason(&RejectAll::default()).await;
        reviewer_cases::an_unreachable_reviewer_is_a_transient_error(&UnreachableReviewer).await;
    }
}

#[cfg(test)]
mod pass_tests {
    use std::sync::Arc;

    use adam_memory::DynPromotionPass;

    use super::*;

    fn builtin(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
        Arc::new(fixture.builtin(script))
    }

    mod reference_conforms {
        use super::*;

        promotion_pass_conformance!(builtin);
    }

    /// Run `case` against `make` on a task of its own: whether it panicked.
    async fn fails<F, Fut>(case: F, make: MakePass) -> bool
    where
        F: FnOnce(MakePass) -> Fut,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(case(make)).await.is_err()
    }

    #[tokio::test]
    async fn a_pass_that_advances_on_a_failure_fails_the_failed_judge_case() {
        fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
            Arc::new(pass_doubles::WatermarkAlwaysAdvances(
                fixture.builtin(script),
            ))
        }
        assert!(fails(pass_cases::a_failed_judge_advances_nothing, make).await);
    }

    #[tokio::test]
    async fn a_pass_that_records_on_a_reject_fails_the_rejected_case() {
        fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
            Arc::new(pass_doubles::records_on_reject(fixture, script))
        }
        assert!(fails(pass_cases::a_rejected_candidate_is_never_served, make).await);
    }

    #[tokio::test]
    async fn a_pass_that_promotes_one_l1_scope_alone_fails_the_lone_scope_case() {
        fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
            Arc::new(pass_doubles::promotes_one_l1_scope_alone(fixture, script))
        }
        assert!(fails(pass_cases::one_l1_scope_alone_is_never_a_candidate, make).await);
    }

    #[tokio::test]
    async fn a_pass_that_trusts_an_id_from_the_judge_fails_the_rule_case() {
        fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
            Arc::new(pass_doubles::TrustsAnyIdFromTheJudge::new(fixture, script))
        }
        assert!(fails(pass_cases::a_verdict_that_breaks_the_rule_is_refused, make).await);
    }
}
