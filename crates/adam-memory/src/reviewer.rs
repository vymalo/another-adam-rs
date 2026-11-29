//! The reviewer port: the judgement between the promotion rule and L2 (ADR 0093 decision 5).
//!
//! The rule ([`candidates`](crate::candidates)) only says a problem holds across L1 scopes; whether
//! it is worth serving is a judgement, and a [`Reviewer`] makes it. It answers a [`Verdict`] for one
//! [`Candidate`]. **It never writes L2**: an approved verdict becomes a [`LessonDraft`] through
//! [`lesson_draft`], and the promotion pass records that draft through [`Memory`](crate::Memory)
//! (ADR 0081 M7/M8). A reviewer that cannot answer is a [`ReviewError`], never a rejection: a
//! rejection is a decision, an error is the absence of one, and only the first may be recorded as
//! "the reviewer said no".

use adam_error::{BoxError, Classify, ErrorClass};
use async_trait::async_trait;
use thiserror::Error;

use crate::{Candidate, LessonDraft, LessonProvenance};

/// The most bytes a verdict's reason may hold: a lesson field's bound
/// ([`LessonLimits`](crate::LessonLimits)`::default().field_bytes`, 1 KiB), so a reason a reviewer can give is one the
/// lesson side could store.
pub const MAX_REASON_BYTES: usize = 1024;

/// What a reviewer answers for one candidate. A **closed** set: a new verdict must fail to compile
/// in every host (CLAUDE.md rule 3).
///
/// Build one with [`Verdict::approve`] or [`Verdict::reject`], which check the reason; the variants
/// are public so a host can match them exhaustively, which also means a value built by hand is
/// unchecked. [`Verdict::validate`] checks one, and [`lesson_draft`] yields nothing for an approval
/// whose reason fails it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The lesson is worth serving.
    Approve {
        /// Why. Required, non-blank and at most [`MAX_REASON_BYTES`] bytes.
        reason: String,
    },
    /// The lesson is not worth serving.
    Reject {
        /// Why. Required, non-blank and at most [`MAX_REASON_BYTES`] bytes.
        reason: String,
    },
}

impl Verdict {
    /// An approval, with the reason checked.
    ///
    /// # Errors
    ///
    /// [`ReviewError::EmptyReason`] for a blank reason, [`ReviewError::ReasonTooLong`] for one over
    /// [`MAX_REASON_BYTES`].
    pub fn approve(reason: impl Into<String>) -> Result<Self, ReviewError> {
        Ok(Self::Approve {
            reason: checked(reason.into())?,
        })
    }

    /// A rejection, with the reason checked. See [`approve`](Self::approve).
    ///
    /// # Errors
    ///
    /// As [`approve`](Self::approve).
    pub fn reject(reason: impl Into<String>) -> Result<Self, ReviewError> {
        Ok(Self::Reject {
            reason: checked(reason.into())?,
        })
    }

    /// Whether the reviewer approved.
    #[must_use]
    pub fn is_approved(&self) -> bool {
        matches!(self, Self::Approve { .. })
    }

    /// The reviewer's reason.
    #[must_use]
    pub fn reason(&self) -> &str {
        match self {
            Self::Approve { reason } | Self::Reject { reason } => reason,
        }
    }

    /// Check a verdict built by hand: the reason is non-blank and within [`MAX_REASON_BYTES`].
    ///
    /// # Errors
    ///
    /// [`ReviewError::EmptyReason`] or [`ReviewError::ReasonTooLong`].
    pub fn validate(&self) -> Result<(), ReviewError> {
        check(self.reason())
    }
}

fn check(reason: &str) -> Result<(), ReviewError> {
    if reason.trim().is_empty() {
        return Err(ReviewError::EmptyReason);
    }
    if reason.len() > MAX_REASON_BYTES {
        return Err(ReviewError::ReasonTooLong {
            bytes: reason.len(),
            limit: MAX_REASON_BYTES,
        });
    }
    Ok(())
}

fn checked(reason: String) -> Result<String, ReviewError> {
    check(&reason)?;
    Ok(reason)
}

/// Why a reviewer gave no usable verdict. Callers decide from [`Classify::class`], never from the
/// variant. **None of these is a rejection**: the candidate stays a candidate and is reviewed again
/// when the pass runs next.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ReviewError {
    /// The reviewer could not be reached or could not answer (its model is down, it timed out).
    /// Transient: a later pass may succeed.
    #[error("the reviewer could not answer")]
    Unavailable {
        /// The reviewer's own error.
        #[source]
        source: BoxError,
    },
    /// The reviewer answered without a reason.
    #[error("the verdict carries no reason")]
    EmptyReason,
    /// The reviewer's reason was longer than [`MAX_REASON_BYTES`].
    #[error("the verdict's reason is {bytes} bytes, over the bound of {limit}")]
    ReasonTooLong {
        /// Its length.
        bytes: usize,
        /// The bound.
        limit: usize,
    },
    /// The reviewer answered, but not with a verdict (an unparseable or unknown answer).
    #[error("the reviewer's answer is not a verdict: {reason}")]
    Malformed {
        /// What was wrong with it.
        reason: String,
    },
}

impl ReviewError {
    /// A reviewer that could not answer, for an adapter: wraps the reviewer's own error.
    pub fn unavailable(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Unavailable {
            source: Box::new(error),
        }
    }
}

impl Classify for ReviewError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable { .. } => ErrorClass::Transient,
            Self::EmptyReason | Self::ReasonTooLong { .. } | Self::Malformed { .. } => {
                ErrorClass::Invalid
            }
        }
    }
}

/// The reviewer port: judge one candidate.
///
/// An implementer answers a [`Verdict`] whose reason passes [`Verdict::validate`], or a
/// [`ReviewError`]; it never answers `Reject` because it could not decide, and it keeps no state a
/// second review of the same candidate would need (the pass may re-review after any failure). It
/// never writes L2 and never reads it: the candidate is all it is given.
///
/// A new required method breaks every implementer, so say so in the pull request and the crate
/// README (CLAUDE.md rule 2).
#[async_trait]
pub trait Reviewer: Send + Sync + 'static {
    /// Judge `candidate`.
    ///
    /// # Errors
    ///
    /// [`ReviewError`], whose class says whether to try again (the reviewer could not answer) or
    /// not (it answered badly).
    async fn review(&self, candidate: &Candidate) -> Result<Verdict, ReviewError>;
}

/// A [`Reviewer`] held behind an `Arc`: what a host or the promotion pass is given.
pub type DynReviewer = std::sync::Arc<dyn Reviewer>;

#[async_trait]
impl<T: Reviewer + ?Sized> Reviewer for std::sync::Arc<T> {
    async fn review(&self, candidate: &Candidate) -> Result<Verdict, ReviewError> {
        (**self).review(candidate).await
    }
}

/// The lesson an approved verdict makes, and nothing for a rejection.
///
/// Pure: the reviewer never writes L2, so the pass records the returned draft through
/// [`Memory::record`](crate::Memory::record), which scrubs and checks it like every lesson.
///
/// * `Some` only for [`Verdict::Approve`] whose reason passes [`Verdict::validate`] (a hand-built
///   approval with a blank reason fails closed: no draft). `None` for a rejection.
/// * The draft carries the candidate's audience, root cause and remedy. Its **rationale** is empty:
///   the reviewer's reason is the reviewer's, and is for the pass to log, not a field L2 serves.
/// * The provenance's sources are the candidate's L1 scope labels; its review label is `reviewer`
///   alone (ADR 0081 decision 9: "the reviewer's alias, or the run that reviewed it"), so the label
///   is short and the reason cannot push it over a bound. `reviewer` must be non-blank, or `record`
///   refuses the draft.
///
/// A lesson recorded from the draft is `Active` (see [`prepare`](crate::prepare)): `Memory::record`
/// is the approval, so the pass has no further step.
#[must_use]
pub fn lesson_draft(
    candidate: &Candidate,
    verdict: &Verdict,
    reviewer: &str,
) -> Option<LessonDraft> {
    if !verdict.is_approved() || verdict.validate().is_err() {
        return None;
    }
    Some(
        LessonDraft::new(
            candidate.audience.clone(),
            candidate.root_cause.clone(),
            LessonProvenance::new(candidate.l1_scopes.iter().cloned(), reviewer),
        )
        .remedy(candidate.remedy.clone()),
    )
}

#[cfg(test)]
mod tests {
    use adam_core::Timestamp;

    use super::*;
    use crate::{
        Audience, InProcessMemory, LessonLimits, LessonSettings, LessonState, Memory, MemoryScope,
        PromotionId, Scrubber,
    };

    fn candidate() -> Candidate {
        let audience = Audience::new("adam-coder");
        Candidate {
            promotion_id: PromotionId::of("the lockfile was stale", &audience),
            audience,
            root_cause: "the lockfile was stale".to_owned(),
            remedy: "regenerate the lockfile".to_owned(),
            successes: 6,
            failures: 0,
            runs: 5,
            conversations: 3,
            l1_scopes: vec!["l1-a".to_owned(), "l1-b".to_owned()],
            wilson_lower_bound: 0.61,
        }
    }

    fn memory() -> InProcessMemory {
        InProcessMemory::new(
            LessonSettings::new(Scrubber::new(|text| text.to_owned())),
            MemoryScope::new("release-1"),
        )
    }

    #[test]
    fn the_limit_is_a_lesson_field() {
        assert_eq!(MAX_REASON_BYTES, LessonLimits::default().field_bytes);
    }

    #[test]
    fn a_reason_is_required_and_bounded() {
        assert!(matches!(
            Verdict::approve("  \n"),
            Err(ReviewError::EmptyReason)
        ));
        assert!(matches!(Verdict::reject(""), Err(ReviewError::EmptyReason)));
        let long = "x".repeat(MAX_REASON_BYTES + 1);
        assert!(matches!(
            Verdict::approve(long.clone()),
            Err(ReviewError::ReasonTooLong { bytes, limit })
                if bytes == MAX_REASON_BYTES + 1 && limit == MAX_REASON_BYTES
        ));
        assert!(Verdict::reject(long).is_err());
        let exact = Verdict::approve("x".repeat(MAX_REASON_BYTES)).expect("at the bound");
        assert!(exact.is_approved());
        assert_eq!(exact.reason().len(), MAX_REASON_BYTES);
        assert!(exact.validate().is_ok());
        let reject = Verdict::reject("flaky").expect("a reason");
        assert!(!reject.is_approved());
        assert_eq!(reject.reason(), "flaky");
        // A hand-built value is unchecked until validated.
        assert!(
            Verdict::Approve {
                reason: String::new()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn the_class_table_is_exhaustive() {
        let cases: Vec<(ReviewError, ErrorClass)> = vec![
            (
                ReviewError::unavailable(std::io::Error::other("model down")),
                ErrorClass::Transient,
            ),
            (ReviewError::EmptyReason, ErrorClass::Invalid),
            (
                ReviewError::ReasonTooLong { bytes: 2, limit: 1 },
                ErrorClass::Invalid,
            ),
            (
                ReviewError::Malformed {
                    reason: "no verdict".to_owned(),
                },
                ErrorClass::Invalid,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.class(), expected, "{error}");
        }
    }

    #[test]
    fn a_rejection_never_yields_a_draft() {
        let verdict = Verdict::reject("the remedy is a workaround").expect("a reason");
        assert!(lesson_draft(&candidate(), &verdict, "reviewer-1").is_none());
    }

    #[test]
    fn an_unchecked_approval_fails_closed() {
        let blank = Verdict::Approve {
            reason: " ".to_owned(),
        };
        assert!(lesson_draft(&candidate(), &blank, "reviewer-1").is_none());
    }

    #[test]
    fn an_approval_makes_the_draft_of_the_candidate() {
        let verdict = Verdict::approve("holds in two scopes").expect("a reason");
        let draft = lesson_draft(&candidate(), &verdict, "reviewer-1").expect("an approval");
        assert_eq!(draft.audience, Audience::new("adam-coder"));
        assert_eq!(draft.root_cause, "the lockfile was stale");
        assert_eq!(draft.remedy, "regenerate the lockfile");
        assert!(draft.rationale.is_empty());
        assert_eq!(draft.provenance.sources, ["l1-a", "l1-b"]);
        assert_eq!(draft.provenance.review, "reviewer-1");
    }

    #[tokio::test]
    async fn an_approved_draft_is_recorded_active() {
        let verdict = Verdict::approve("holds in two scopes").expect("a reason");
        let draft = lesson_draft(&candidate(), &verdict, "reviewer-1").expect("an approval");
        let memory = memory();
        let lesson = memory.record(draft).await.expect("prepare accepts it");
        assert_eq!(lesson.state, LessonState::Active);
        assert_eq!(lesson.created, lesson.updated);
        assert!(lesson.created <= Timestamp::now());
        assert_eq!(
            memory
                .recall(&Audience::new("adam-coder"))
                .await
                .expect("readable")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn a_blank_reviewer_is_refused_by_the_record() {
        let verdict = Verdict::approve("ok").expect("a reason");
        let draft = lesson_draft(&candidate(), &verdict, " ").expect("an approval");
        let error = memory()
            .record(draft)
            .await
            .expect_err("a blank review label");
        assert_eq!(error.class(), ErrorClass::Invalid);
    }
}
