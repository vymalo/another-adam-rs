//! The promotion pass: one scheduled turn of the machinery between L1 and L2 (ADR 0096).
//!
//! ADR 0093 left the pieces ([`evidence`], [`candidates`], a [`Reviewer`], [`Memory`]) and no pass
//! that composes them. [`PromotionPass`] is that port: one [`run`](PromotionPass::run) sends L1's
//! changed problems to L2 as evidence, finds the candidates by the pure rule, gets a verdict for
//! each, records the approved ones and reports. [`BuiltinPass`] is the default adapter and composes
//! exactly what exists; a delegating adapter (a later slice) keeps the same port.
//!
//! * **Idempotent.** Evidence is an upsert by promotion id and L1 scope, [`candidates`] never makes
//!   one for a lesson L2 already holds and a lesson is keyed by audience and root cause, so a pass
//!   run twice, by two schedulers or after a crash, leaves what one clean pass leaves.
//! * **The watermark selects what L1 resubmits, not what is judged.** The judge half always reads
//!   the evidence of the whole `window`, so a *deferred* candidate is seen again. The watermark moves
//!   forward only when the pass answers `Ok` ([`PassReport::next_watermark`]): the caller keeps the
//!   old one when it gets an error, and nothing in this module stores one.
//! * **Nothing the judge says writes what the rule did not make.** A verdict is only ever applied to
//!   the candidate it was asked for, and [`Memory::record`] scrubs and bounds the lesson.

use std::sync::Arc;

use adam_core::Timestamp;
use adam_core::time::span_of;
use adam_error::{BoxError, Classify, ErrorClass, report};
use async_trait::async_trait;
use thiserror::Error;

use crate::{
    Audience, Candidate, DynEvidence, DynMemory, DynReviewer, DynSiMemory, EvidenceLimits, Holder,
    MemoryError, Problem, PromotionId, PromotionPolicy, ReviewError, Scope, candidates, evidence,
    lesson_draft,
};

/// What one pass is asked to do. Build it with [`PassInput::new`] and the setters; a new field is
/// not a breaking change.
///
/// Which L2 scope the pass writes to is the [`Evidence`](crate::Evidence) and
/// [`Memory`](crate::Memory) the adapter was built with, not an input: an adapter never reaches
/// another scope.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PassInput {
    /// The audience this process's L1 problems are filed under (the audience their lessons would
    /// be served to). The judge half covers every audience the evidence holds.
    pub audience: Audience,
    /// The time of the pass. The window is `now - policy.window`.
    pub now: Timestamp,
    /// The previous pass's [`PassReport::next_watermark`]: L1 resubmits only the problems with an
    /// attempt observed at or after it. `None` is a first pass, which resubmits every problem.
    pub watermark: Option<Timestamp>,
    /// The thresholds of the rule and its success score.
    pub policy: PromotionPolicy,
}

impl PassInput {
    /// A pass for `audience` at `now`, with no watermark and the default policy.
    #[must_use]
    pub fn new(audience: Audience, now: Timestamp) -> Self {
        Self {
            audience,
            now,
            watermark: None,
            policy: PromotionPolicy::default(),
        }
    }

    /// The watermark a pass that answered `Ok` reports: the input's, or `now` when that is later,
    /// never before the held one.
    #[must_use]
    pub fn next_watermark(&self) -> Timestamp {
        self.watermark.map_or(self.now, |held| held.max(self.now))
    }

    /// The previous pass's watermark.
    #[must_use]
    pub fn watermark(mut self, watermark: Timestamp) -> Self {
        self.watermark = Some(watermark);
        self
    }

    /// The deployment's thresholds.
    #[must_use]
    pub fn policy(mut self, policy: PromotionPolicy) -> Self {
        self.policy = policy;
        self
    }
}

/// Why a candidate was neither promoted nor rejected: it is judged again by the next pass. A
/// **closed** set (CLAUDE.md rule 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deferral {
    /// The judge answered nothing for it.
    NoVerdict,
    /// The delegate it was sent to deferred it, with the delegate's reason.
    Delegate(String),
    /// The judge could not be reached for it ([`ReviewError::Unavailable`]).
    Unavailable,
    /// The judge's answer, or L2, refused it, with the reason. A refusal is not the judge saying no.
    Refused(String),
}

/// What a pass did: data for the log and the caller, **never the truth** (L2 is).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PassReport {
    /// How many evidence records L1 sent to L2.
    pub evidence_submitted: u32,
    /// The candidates recorded as lessons (a lesson L2 already held is not a candidate).
    pub promoted: Vec<PromotionId>,
    /// The candidates the judge rejected, with its reason. A rejection writes nothing.
    pub rejected: Vec<(PromotionId, String)>,
    /// The candidates left to the next pass, and why.
    pub deferred: Vec<(PromotionId, Deferral)>,
    /// The watermark the caller keeps **when it received this report**: never before the input's.
    pub next_watermark: Timestamp,
}

impl PassReport {
    /// An empty report for a pass that submitted `evidence_submitted` records.
    #[must_use]
    pub fn new(evidence_submitted: u32, next_watermark: Timestamp) -> Self {
        Self {
            evidence_submitted,
            promoted: Vec::new(),
            rejected: Vec::new(),
            deferred: Vec::new(),
            next_watermark,
        }
    }
}

/// Why a pass failed. Callers decide from [`Classify::class`], never from the variant; **a failed
/// pass moves no watermark**, and what it wrote is idempotent.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum PassError {
    /// L1, the evidence or the lessons could not be read or written. The class is the memory
    /// error's.
    #[error("the memory refused the pass")]
    Memory {
        /// The memory's own error.
        #[source]
        source: MemoryError,
    },
    /// The judge gave no usable answer for any candidate (it is down, or answers nothing valid).
    /// The class is the first review error's: `Transient` for an unreachable reviewer.
    #[error("the judge answered none of the {candidates} candidates")]
    Judge {
        /// How many candidates it was asked about.
        candidates: usize,
        /// The first review error.
        #[source]
        source: ReviewError,
    },
    /// An adapter's own failure, boxed (a delegate over the network, say).
    #[error("the promotion pass failed")]
    Adapter {
        /// The class the adapter decided.
        class: ErrorClass,
        /// The adapter's error.
        #[source]
        source: BoxError,
    },
}

impl Classify for PassError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Memory { source } => source.class(),
            Self::Judge { source, .. } => source.class(),
            Self::Adapter { class, .. } => *class,
        }
    }
}

impl From<MemoryError> for PassError {
    fn from(source: MemoryError) -> Self {
        Self::Memory { source }
    }
}

/// The promotion pass port (ADR 0096 decision 1): one turn of L1 to L2.
///
/// The L1 handle, [`Evidence`](crate::Evidence), [`Memory`](crate::Memory) and the judge are given
/// to an adapter when it is built, so the trait names no store and no driver. An implementer keeps
/// the four promises the testkit's `promotion_pass_conformance!` checks: the same evidence twice is
/// one lesson; a rejection, an error, a deferral and a verdict for something the rule did not make
/// a candidate write nothing; one L1 scope alone is never a candidate; and a failed judge answers
/// `Err`, so the caller keeps its watermark.
///
/// A new required method breaks every implementer, so say so in the pull request and the crate
/// README (CLAUDE.md rule 2).
#[async_trait]
pub trait PromotionPass: Send + Sync + 'static {
    /// Run one pass.
    ///
    /// # Errors
    ///
    /// [`PassError`], whose class says whether the next scheduled pass may succeed. On `Err` the
    /// caller keeps its watermark.
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError>;
}

/// A [`PromotionPass`] held behind an `Arc`: what a schedule is given.
pub type DynPromotionPass = Arc<dyn PromotionPass>;

#[async_trait]
impl<T: PromotionPass + ?Sized> PromotionPass for Arc<T> {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        (**self).run(input).await
    }
}

/// The built-in [`PromotionPass`]: the evidence, the rule, a [`Reviewer`](crate::Reviewer) and the
/// lessons of this crate, composed (ADR 0096 decision 4).
///
/// In order: read this process's L1 and submit the evidence of the problems the watermark selects;
/// gather the evidence of the whole window; find the candidates; ask the reviewer about each; then
/// record the approved ones. Every review happens before the first write, so a judge that is down
/// writes nothing.
///
/// * A reviewer error on **one** candidate defers it ([`Deferral::Unavailable`] for a `Transient`
///   one, [`Deferral::Refused`] for a bad answer). A reviewer that answers **none** of the
///   candidates fails the pass ([`PassError::Judge`]), so a down judge advances nothing.
/// * A rejection writes nothing and is not remembered: the candidate is asked about again next pass.
/// * [`Memory::record`](crate::Memory::record) refusing a lesson defers that candidate; a backend
///   failure fails the pass, and what was recorded stays (each write is idempotent).
pub struct BuiltinPass {
    local: PassLocal,
    memory: DynMemory,
    reviewer: DynReviewer,
    review_label: String,
}

impl BuiltinPass {
    /// A pass over this process's L1 `l1` (read at `l1_scope`), filing its evidence under the opaque
    /// label `l1_label` (never an L1 key: ADR 0096 decision 5), into `evidence`, judged by
    /// `reviewer`, with approvals recorded into `memory`.
    #[must_use]
    pub fn new(
        l1: DynSiMemory,
        l1_scope: Scope,
        l1_label: impl Into<String>,
        evidence: DynEvidence,
        memory: DynMemory,
        reviewer: DynReviewer,
    ) -> Self {
        Self {
            local: PassLocal::new(l1, l1_scope, l1_label, evidence, memory.clone()),
            memory,
            reviewer,
            review_label: "reviewer".to_owned(),
        }
    }

    /// The evidence adapter's bounds, when they are not the defaults.
    #[must_use]
    pub fn limits(mut self, limits: EvidenceLimits) -> Self {
        self.local = self.local.limits(limits);
        self
    }

    /// The label a lesson's review provenance carries (default `reviewer`). It must be non-blank.
    #[must_use]
    pub fn review_label(mut self, label: impl Into<String>) -> Self {
        self.review_label = label.into();
        self
    }
}

/// The two local halves of a pass, which every adapter shares (ADR 0096): the **L1 half** (submit the
/// evidence of the problems the watermark selects) and the **judge half's input** (the candidates the
/// pure rule finds over the whole window). What differs between adapters is who judges them, so
/// [`BuiltinPass`] and a delegating adapter are built over one of these and cannot drift on the rule.
pub struct PassLocal {
    l1: DynSiMemory,
    l1_scope: Scope,
    l1_label: String,
    evidence: DynEvidence,
    memory: DynMemory,
    limits: EvidenceLimits,
}

impl PassLocal {
    /// This process's L1 `l1` (read at `l1_scope`), filing its evidence under the opaque label
    /// `l1_label` (never an L1 key: ADR 0096 decision 5) into `evidence`; `memory` is read to find
    /// the lessons L2 already serves, so a lesson is never made a candidate twice.
    #[must_use]
    pub fn new(
        l1: DynSiMemory,
        l1_scope: Scope,
        l1_label: impl Into<String>,
        evidence: DynEvidence,
        memory: DynMemory,
    ) -> Self {
        Self {
            l1,
            l1_scope,
            l1_label: l1_label.into(),
            evidence,
            memory,
            limits: EvidenceLimits::default(),
        }
    }

    /// The evidence adapter's bounds, when they are not the defaults.
    #[must_use]
    pub fn limits(mut self, limits: EvidenceLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The L1 half: submit the evidence of the problems the watermark selects; how many.
    ///
    /// # Errors
    ///
    /// [`PassError::Memory`] when L1 cannot be read or L2 refuses or cannot take the evidence.
    pub async fn submit_evidence(&self, input: &PassInput) -> Result<u32, PassError> {
        let problems = self.l1.recall(&self.l1_scope).await?;
        let selected = select(problems, &input.audience, input.watermark);
        let drafts = evidence(
            &selected,
            &input.audience,
            &self.l1_label,
            &input.policy,
            &self.limits,
            input.now,
        );
        let mut submitted = 0_u32;
        for draft in drafts {
            self.evidence.submit(draft).await?;
            submitted = submitted.saturating_add(1);
        }
        Ok(submitted)
    }

    /// The judge half's input: the candidates over the whole window, whatever the watermark.
    ///
    /// # Errors
    ///
    /// [`PassError::Memory`] when L2 cannot be read.
    pub async fn candidates(&self, input: &PassInput) -> Result<Vec<Candidate>, PassError> {
        let since = input.now - span_of(input.policy.window);
        let records = self.evidence.gather(since).await?;
        let mut audiences: Vec<&Audience> = records.iter().map(|record| &record.audience).collect();
        audiences.sort();
        audiences.dedup();
        let mut lessons = Vec::new();
        for audience in audiences {
            lessons.extend(self.memory.recall(audience).await?);
        }
        Ok(candidates(&records, &lessons, &input.policy, input.now))
    }
}

/// The opaque label an L1 scope is filed under in L2 evidence (ADR 0096 decision 5): `l1:` and the
/// first 16 hexadecimal digits of HMAC-SHA-256 of the scope's serialised key under `key`.
///
/// A delegate (or anyone reading L2) can tell that two scopes differ and count how many agreed,
/// and cannot recover the key, the deployment, the caller or the agent from it. The same key and
/// scope always give the same label, so a resubmission is an upsert; another `key` gives other
/// labels, so a deployment that rotates it simply files new evidence. An empty `key` is allowed
/// (the hash is then unkeyed); a deployment gives a real one, see `adam-schedule`'s settings.
#[must_use]
pub fn l1_label(key: &[u8], scope: &Scope) -> String {
    let text = serde_json::to_vec(scope).unwrap_or_default();
    let mac = hmac_sha256(key, &text);
    let hex: String = mac.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("l1:{hex}")
}

/// The label of `scope` in the L1 of `agent`. As [`l1_label`], but where several agents share the
/// scope (a project's) each has a label of its own: they file into one place, and one label would
/// have each replace what the other saw.
#[must_use]
pub fn l1_label_of(key: &[u8], scope: &Scope, agent: &str) -> String {
    match scope.holder() {
        Holder::Project { .. } => {
            let mut own = key.to_vec();
            own.push(0x1f);
            own.extend_from_slice(agent.as_bytes());
            l1_label(&own, scope)
        }
        Holder::Caller { .. } | Holder::Person { .. } | Holder::Agent { .. } => {
            l1_label(key, scope)
        }
    }
}

/// HMAC-SHA-256 (RFC 2104), by hand: the one place this crate needs a MAC, over the `sha2` it has.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    const BLOCK: usize = 64;
    let mut block = [0_u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// The problems L1 resubmits: every problem that shares a promotion id with a problem having an
/// attempt observed at or after the watermark, so a record's totals are never made of part of a
/// problem. No watermark selects all.
fn select(
    problems: Vec<Problem>,
    audience: &Audience,
    watermark: Option<Timestamp>,
) -> Vec<Problem> {
    let Some(watermark) = watermark else {
        return problems;
    };
    let changed: std::collections::BTreeSet<PromotionId> = problems
        .iter()
        .filter(|problem| {
            problem
                .attempts
                .iter()
                .any(|attempt| attempt.observed_at.is_some_and(|at| at >= watermark))
        })
        .map(|problem| PromotionId::of(&problem.root_cause, audience))
        .collect();
    problems
        .into_iter()
        .filter(|problem| changed.contains(&PromotionId::of(&problem.root_cause, audience)))
        .collect()
}

#[async_trait]
impl PromotionPass for BuiltinPass {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        let mut out = PassReport::new(
            self.local.submit_evidence(input).await?,
            input.next_watermark(),
        );
        let candidates = self.local.candidates(input).await?;

        let mut verdicts = Vec::with_capacity(candidates.len());
        let mut first_error: Option<ReviewError> = None;
        for candidate in candidates {
            match self.reviewer.review(&candidate).await {
                Ok(verdict) => match verdict.validate() {
                    Ok(()) => verdicts.push((candidate, verdict)),
                    Err(error) => defer(&mut out, &candidate, Deferral::Refused(report(&error))),
                },
                Err(error) => {
                    let deferral = match error.class() {
                        ErrorClass::Transient => Deferral::Unavailable,
                        _ => Deferral::Refused(report(&error)),
                    };
                    defer(&mut out, &candidate, deferral);
                    first_error.get_or_insert(error);
                }
            }
        }
        if verdicts.is_empty()
            && let Some(source) = first_error
        {
            return Err(PassError::Judge {
                candidates: out.deferred.len(),
                source,
            });
        }

        for (candidate, verdict) in verdicts {
            let Some(draft) = lesson_draft(&candidate, &verdict, &self.review_label) else {
                out.rejected
                    .push((candidate.promotion_id, verdict.reason().to_owned()));
                continue;
            };
            match self.memory.record(draft).await {
                Ok(_) => out.promoted.push(candidate.promotion_id),
                Err(error) if error.is_retryable() => return Err(error.into()),
                Err(error) => defer(&mut out, &candidate, Deferral::Refused(report(&error))),
            }
        }
        Ok(out)
    }
}

fn defer(out: &mut PassReport, candidate: &Candidate, why: Deferral) {
    out.deferred.push((candidate.promotion_id.clone(), why));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_class_of_a_pass_error_is_its_sources() {
        let cases: Vec<(PassError, ErrorClass)> = vec![
            (
                MemoryError::backend(std::io::Error::other("disk")).into(),
                ErrorClass::Transient,
            ),
            (
                MemoryError::EvidenceFull { limit: 1 }.into(),
                ErrorClass::Rejected,
            ),
            (
                PassError::Judge {
                    candidates: 1,
                    source: ReviewError::unavailable(std::io::Error::other("down")),
                },
                ErrorClass::Transient,
            ),
            (
                PassError::Judge {
                    candidates: 1,
                    source: ReviewError::EmptyReason,
                },
                ErrorClass::Invalid,
            ),
            (
                PassError::Adapter {
                    class: ErrorClass::Unsupported,
                    source: Box::new(std::io::Error::other("no extension")),
                },
                ErrorClass::Unsupported,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.class(), expected, "{error}");
        }
    }

    /// RFC 4231 test cases 2 and 6.
    #[test]
    fn the_mac_is_hmac_sha256() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let long = [0xaa_u8; 131];
        let mac = hmac_sha256(
            &long,
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn a_label_is_stable_keyed_and_holds_no_scope_text() {
        let a = Scope::agent("deployment-x", "caller-y", "agent-z");
        let b = Scope::agent("deployment-x", "caller-y", "agent-w");
        let label = l1_label(b"k1", &a);
        assert_eq!(label, l1_label(b"k1", &a));
        assert_ne!(label, l1_label(b"k1", &b));
        assert_ne!(label, l1_label(b"k2", &a));
        assert!(label.starts_with("l1:") && label.len() == 3 + 16);
        for part in ["deployment-x", "caller-y", "agent-z"] {
            assert!(!label.contains(part));
        }
    }

    #[test]
    fn an_input_has_no_watermark_until_given_one() {
        let now = Timestamp::now();
        let input = PassInput::new(Audience::new("adam-coder"), now);
        assert!(input.watermark.is_none());
        assert_eq!(input.watermark(now).watermark, Some(now));
    }
}
