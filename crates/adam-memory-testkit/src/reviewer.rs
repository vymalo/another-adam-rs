//! The reviewers a test uses, the conformance cases of the [`Reviewer`] port (ADR 0093 decision 5,
//! slice S4), the `reviewer_conformance!` macro and the doubles the cases must reject.
//!
//! [`ApproveAll`], [`RejectAll`] and [`UnreachableReviewer`] are **test-only**: they judge nothing.
//! None is a default, and none belongs in a deployment.

use std::sync::Mutex;
use std::sync::PoisonError;

use adam_error::{Classify, ErrorClass};
use adam_memory::{Audience, Candidate, ReviewError, Reviewer, Verdict, candidates};
use async_trait::async_trait;

use crate::{promotion_now, record};

/// A reviewer that approves every candidate, with a fixed reason. Test-only.
#[derive(Clone, Debug)]
pub struct ApproveAll {
    reason: String,
}

impl ApproveAll {
    /// An approving reviewer that always gives `reason`.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl Default for ApproveAll {
    fn default() -> Self {
        Self::new("approved by the test reviewer")
    }
}

#[async_trait]
impl Reviewer for ApproveAll {
    async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
        Verdict::approve(self.reason.clone())
    }
}

/// A reviewer that rejects every candidate, with a fixed reason. Test-only.
#[derive(Clone, Debug)]
pub struct RejectAll {
    reason: String,
}

impl RejectAll {
    /// A rejecting reviewer that always gives `reason`.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl Default for RejectAll {
    fn default() -> Self {
        Self::new("rejected by the test reviewer")
    }
}

#[async_trait]
impl Reviewer for RejectAll {
    async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
        Verdict::reject(self.reason.clone())
    }
}

/// A reviewer that can never answer: every review is a [`ReviewError::Unavailable`], of class
/// `Transient`. Test-only.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnreachableReviewer;

#[async_trait]
impl Reviewer for UnreachableReviewer {
    async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
        Err(ReviewError::unavailable(std::io::Error::other(
            "the reviewer's model is unreachable",
        )))
    }
}

/// A candidate the reference rule makes under the default policy: two L1 scopes, 6 successes,
/// 5 runs and 3 conversations, for `adam-coder`.
///
/// # Panics
///
/// When the rule finds no candidate (it always does for this evidence).
#[must_use]
pub fn candidate() -> Candidate {
    let audience = Audience::new("adam-coder");
    let root = "the lockfile was stale";
    let clean = [adam_memory::Outcome::Success; 3];
    let records = [
        record(&audience, "l1-a", root, (3, 0, 3, 2), &clean, 1),
        record(&audience, "l1-b", root, (3, 0, 2, 1), &clean, 2),
    ];
    candidates(
        &records,
        &[],
        &adam_memory::PromotionPolicy::default(),
        promotion_now(),
    )
    .into_iter()
    .next()
    .expect("evidence at every threshold is a candidate")
}

/// The cases, as plain functions for harnesses that do not use the macro. Each takes a reviewer
/// made fresh for the case.
pub mod reviewer_cases {
    use super::*;

    /// Whatever a reviewer answers is a verdict with a non-blank reason within the bound, never an
    /// invalid one: an error is a [`ReviewError`], not a blank verdict.
    ///
    /// # Panics
    ///
    /// When the verdict's reason is blank or over the bound.
    pub async fn a_verdict_always_has_a_bounded_reason(reviewer: &dyn Reviewer) {
        let verdict = reviewer
            .review(&candidate())
            .await
            .expect("a reachable reviewer answers");
        verdict
            .validate()
            .expect("a verdict's reason is non-blank and bounded");
    }

    /// The same candidate reviewed twice, and another between them, is reviewed independently:
    /// each review answers a valid verdict, so the reviewer needs no hidden state (the pass
    /// re-reviews a candidate after any failure).
    ///
    /// # Panics
    ///
    /// When a later review is refused or invalid.
    pub async fn the_same_candidate_twice_is_reviewed_independently(reviewer: &dyn Reviewer) {
        let first = candidate();
        let mut other = candidate();
        other.root_cause = "the cache key ignored the toolchain".to_owned();
        for candidate in [&first, &other, &first] {
            let verdict = reviewer
                .review(candidate)
                .await
                .expect("each review answers, whatever was reviewed before");
            verdict.validate().expect("a valid reason every time");
        }
    }

    /// A reviewer that cannot answer is an error of class `Transient`, never a verdict (least of
    /// all a `Reject`).
    ///
    /// # Panics
    ///
    /// When the reviewer answers a verdict, or the error's class is not `Transient`.
    pub async fn an_unreachable_reviewer_is_a_transient_error(reviewer: &dyn Reviewer) {
        match reviewer.review(&candidate()).await {
            Ok(verdict) => panic!("an unreachable reviewer answered {verdict:?}"),
            Err(error) => assert_eq!(error.class(), ErrorClass::Transient, "{error}"),
        }
    }
}

/// Reviewers each correct but for one rule, which a case must reject.
pub mod reviewer_doubles {
    use super::*;

    /// Answers a `Reject` whose reason is blank, built by hand. Fails
    /// [`reviewer_cases::a_verdict_always_has_a_bounded_reason`].
    #[derive(Clone, Copy, Debug, Default)]
    pub struct BlankReasonReviewer;

    #[async_trait]
    impl Reviewer for BlankReasonReviewer {
        async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
            Ok(Verdict::Reject {
                reason: String::new(),
            })
        }
    }

    /// Answers a verdict the first time and an error the second: hidden state a re-review cannot
    /// have. Fails [`reviewer_cases::the_same_candidate_twice_is_reviewed_independently`].
    #[derive(Debug, Default)]
    pub struct OneShotReviewer {
        calls: Mutex<u32>,
    }

    #[async_trait]
    impl Reviewer for OneShotReviewer {
        async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            *calls += 1;
            if *calls > 1 {
                return Err(ReviewError::Malformed {
                    reason: "already reviewed".to_owned(),
                });
            }
            Verdict::approve("the first review")
        }
    }

    /// Maps "cannot answer" to a `Reject`: a decision where there was none. Fails
    /// [`reviewer_cases::an_unreachable_reviewer_is_a_transient_error`].
    #[derive(Clone, Copy, Debug, Default)]
    pub struct RejectsWhenUnreachable;

    #[async_trait]
    impl Reviewer for RejectsWhenUnreachable {
        async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
            Verdict::reject("the reviewer was unreachable")
        }
    }

    /// Reports an unreachable reviewer as an invalid answer: the wrong class, so the pass would
    /// not retry. Fails [`reviewer_cases::an_unreachable_reviewer_is_a_transient_error`].
    #[derive(Clone, Copy, Debug, Default)]
    pub struct UnreachableAsInvalid;

    #[async_trait]
    impl Reviewer for UnreachableAsInvalid {
        async fn review(&self, _candidate: &Candidate) -> Result<Verdict, ReviewError> {
            Err(ReviewError::Malformed {
                reason: "no answer".to_owned(),
            })
        }
    }
}

/// Run the [`Reviewer`] cases against an adapter.
///
/// `reviewer_conformance!(make)` writes the cases that need only a working reviewer (a verdict's
/// reason is non-blank and bounded; one candidate reviewed twice is reviewed independently).
/// `reviewer_conformance!(make, unreachable)` adds the case that a reviewer that cannot answer is a
/// `Transient` error, never a verdict; the adapter supplies `unreachable`, a `fn() -> DynReviewer`
/// for the same adapter pointed at nothing. Both are `fn() -> DynReviewer`; the cases are
/// `#[tokio::test]`s, so the calling crate needs `tokio` with `macros` as a dev-dependency.
///
/// An agent-backed reviewer answers from a model, so the cases never compare verdicts.
///
/// ```ignore
/// fn make() -> adam_memory::DynReviewer { std::sync::Arc::new(adam_memory_testkit::ApproveAll::default()) }
/// fn unreachable() -> adam_memory::DynReviewer { std::sync::Arc::new(adam_memory_testkit::UnreachableReviewer) }
/// adam_memory_testkit::reviewer_conformance!(crate::make, crate::unreachable);
/// ```
#[macro_export]
macro_rules! reviewer_conformance {
    ($make:path $(, $unreachable:path)?) => {
        #[allow(missing_docs)]
        mod reviewer_conformance {
            #[allow(unused_imports)]
            use super::*;

            #[::tokio::test]
            async fn a_verdict_always_has_a_bounded_reason() {
                let reviewer = $make();
                $crate::reviewer_cases::a_verdict_always_has_a_bounded_reason(&*reviewer).await;
            }

            #[::tokio::test]
            async fn the_same_candidate_twice_is_reviewed_independently() {
                let reviewer = $make();
                $crate::reviewer_cases::the_same_candidate_twice_is_reviewed_independently(
                    &*reviewer,
                )
                .await;
            }

            $(
                #[::tokio::test]
                async fn an_unreachable_reviewer_is_a_transient_error() {
                    let reviewer = $unreachable();
                    $crate::reviewer_cases::an_unreachable_reviewer_is_a_transient_error(
                        &*reviewer,
                    )
                    .await;
                }
            )?
        }
    };
}
