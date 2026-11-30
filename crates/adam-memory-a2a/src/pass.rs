//! `A2aPass`: the promotion pass that sends its candidates to another A2A agent (ADR 0096
//! decision 5).
//!
//! The local side keeps the rule: it submits L1's evidence and finds the candidates with
//! [`PassLocal`], exactly as the built-in pass does. The delegate only chooses among the candidates
//! it was sent. Its answer is validated **whole** before the first write, and each approval then goes
//! through `Memory::record`, which scrubs and bounds it. A delegate can withhold a lesson and,
//! within the bounds, word one; it cannot invent one and cannot write L2.

use std::collections::BTreeMap;
use std::time::Duration;

use adam_error::{Classify, report};
use adam_memory::{
    Candidate, Deferral, DynMemory, LessonDraft, LessonProvenance, LessonSettings,
    MAX_REASON_BYTES, MemoryScope, PassError, PassInput, PassLocal, PassReport, PromotionPass,
    Verdict, lesson_draft, prepare,
};
use async_trait::async_trait;
use sha2::{Digest, Sha256};

use crate::delegate::{Delegate, DelegateError};
use crate::wire::{
    Decision, MAX_CANDIDATES, MAX_REQUEST_BYTES, PromotionRequest, PromotionVerdicts,
    REQUEST_SCHEMA, VERDICTS_SCHEMA, WireCandidate, WirePolicy, WireVerdict,
};

/// The reason a refused suggestion is recorded under (ADR 0096, the amendment of 2026-11-29).
pub const SUGGESTION_REFUSED: &str = "suggestion_refused";

/// The review label of a lesson whose text is the candidate's and whose approval is the delegate's.
const DELEGATE_REVIEW: &str = "delegate";

/// The delegating [`PromotionPass`].
///
/// Built over a [`PassLocal`] (L1, the evidence and the lessons), the `Memory` approvals are
/// recorded into, the [`LessonSettings`] that `Memory` was built with (so a suggested text is
/// checked by the same scrubber and bounds before anything is written) and a [`Delegate`], which
/// cannot exist without a valid URL and a token.
pub struct A2aPass {
    local: PassLocal,
    memory: DynMemory,
    settings: LessonSettings,
    delegate: Delegate,
    scope_label: String,
    period: Duration,
}

impl A2aPass {
    /// A pass whose judge is `delegate`.
    #[must_use]
    pub fn new(
        local: PassLocal,
        memory: DynMemory,
        settings: LessonSettings,
        delegate: Delegate,
    ) -> Self {
        Self {
            local,
            memory,
            settings,
            delegate,
            scope_label: String::new(),
            period: Duration::from_secs(3600),
        }
    }

    /// A label of the L2 scope, hashed into the pass id (never sent as it is).
    #[must_use]
    pub fn scope_label(mut self, label: impl Into<String>) -> Self {
        self.scope_label = label.into();
        self
    }

    /// The time the pass id is truncated to (default one hour): passes within a period over the
    /// same candidates share an id, so a retry is one task at a delegate that deduplicates.
    #[must_use]
    pub fn period(mut self, period: Duration) -> Self {
        self.period = period.max(Duration::from_secs(1));
        self
    }

    /// The pass id: a hash of the scope label, the audience, the period `now` falls in and the
    /// candidates, so one pass retried keeps its id and a pass over other candidates does not.
    fn pass_id(&self, input: &PassInput, sent: &[Candidate]) -> String {
        let mut hash = Sha256::new();
        hash.update(b"adam.promotion.pass/v1\0");
        hash.update(self.scope_label.as_bytes());
        hash.update([0]);
        hash.update(input.audience.as_str().as_bytes());
        hash.update([0]);
        let secs = u64::try_from(input.now.as_second()).unwrap_or(0);
        hash.update((secs / self.period.as_secs().max(1)).to_be_bytes());
        let mut ids: Vec<String> = sent.iter().map(|c| c.promotion_id.to_string()).collect();
        ids.sort();
        for id in ids {
            hash.update([0]);
            hash.update(id.as_bytes());
        }
        hash.finalize()
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

impl std::fmt::Debug for A2aPass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("A2aPass")
            .field("delegate", &self.delegate)
            .finish_non_exhaustive()
    }
}

/// What the delegate decided of one candidate, after validation.
#[derive(Debug, PartialEq)]
pub(crate) enum Judged {
    /// Record the candidate's own text.
    Approve {
        reason: String,
    },
    /// Record the delegate's wording of it.
    ApproveWorded {
        reason: String,
        remedy: String,
        rationale: String,
    },
    /// The delegate's suggestion failed a check: that verdict only is refused.
    SuggestionRefused,
    Reject {
        reason: String,
    },
    Defer {
        reason: String,
    },
}

/// Check the whole answer against what was sent, and decide each verdict.
///
/// Anything wrong with the *answer* (its schema, its pass id, an id that was not sent, a repeated
/// one, a blank or over-long reason, a suggestion on a verdict that is not an approval) is an error
/// and nothing is applied. A suggestion that fails a check is only that verdict's
/// [`Judged::SuggestionRefused`].
pub(crate) fn validate(
    sent: &[Candidate],
    pass_id: &str,
    answer: PromotionVerdicts,
    settings: &LessonSettings,
) -> Result<BTreeMap<String, Judged>, DelegateError> {
    let bad = |why: String| DelegateError::Answer(why);
    if answer.schema != VERDICTS_SCHEMA {
        return Err(bad(
            "the schema is not adam.promotion.verdicts/v1".to_owned()
        ));
    }
    if answer.pass_id != pass_id {
        return Err(bad("the answer is for another pass".to_owned()));
    }
    let by_id: BTreeMap<String, &Candidate> = sent
        .iter()
        .map(|candidate| (candidate.promotion_id.to_string(), candidate))
        .collect();
    let mut judged = BTreeMap::new();
    for verdict in answer.verdicts {
        let Some(candidate) = by_id.get(&verdict.promotion_id) else {
            return Err(bad(
                "a verdict names a promotion id that was not sent".to_owned()
            ));
        };
        let reason = verdict.reason.trim();
        if reason.is_empty() {
            return Err(bad("a verdict has a blank reason".to_owned()));
        }
        if verdict.reason.len() > MAX_REASON_BYTES {
            return Err(bad("a verdict's reason is over the size bound".to_owned()));
        }
        let outcome = match verdict.decision {
            Decision::Approve => approve(candidate, &verdict, settings),
            Decision::Reject | Decision::Defer => {
                if verdict.has_suggestion() {
                    return Err(bad("a suggestion is only allowed on an approval".to_owned()));
                }
                if verdict.decision == Decision::Reject {
                    Judged::Reject {
                        reason: verdict.reason.clone(),
                    }
                } else {
                    Judged::Defer {
                        reason: verdict.reason.clone(),
                    }
                }
            }
        };
        if judged
            .insert(verdict.promotion_id.clone(), outcome)
            .is_some()
        {
            return Err(bad("a verdict repeats a promotion id".to_owned()));
        }
    }
    Ok(judged)
}

/// An approval, with its suggestion (if any) checked the way the candidate's own text is.
fn approve(candidate: &Candidate, verdict: &WireVerdict, settings: &LessonSettings) -> Judged {
    let reason = verdict.reason.clone();
    if !verdict.has_suggestion() {
        return Judged::Approve { reason };
    }
    match checked_suggestion(candidate, verdict, settings) {
        Some((remedy, rationale)) => Judged::ApproveWorded {
            reason,
            remedy,
            rationale,
        },
        None => Judged::SuggestionRefused,
    }
}

/// The suggested text, if it passes every check; `None` refuses it.
///
/// It must keep the candidate's root cause and audience (an echo that differs refuses it), and it
/// must pass `prepare`, which is the scrub, the redaction marker, the address check and the size
/// bounds of every lesson, with the settings `Memory` runs.
fn checked_suggestion(
    candidate: &Candidate,
    verdict: &WireVerdict,
    settings: &LessonSettings,
) -> Option<(String, String)> {
    if verdict
        .root_cause
        .as_deref()
        .is_some_and(|root| root != candidate.root_cause)
    {
        return None;
    }
    if verdict
        .audience
        .as_deref()
        .is_some_and(|audience| audience != candidate.audience.as_str())
    {
        return None;
    }
    let remedy = verdict
        .remedy
        .clone()
        .unwrap_or_else(|| candidate.remedy.clone());
    let rationale = verdict.rationale.clone().unwrap_or_default();
    if remedy.trim().is_empty() {
        return None;
    }
    let draft = draft_of(candidate, remedy.clone(), rationale.clone(), "delegate");
    prepare(
        &MemoryScope::new("suggestion"),
        draft,
        settings,
        adam_core::Timestamp::now(),
    )
    .ok()?;
    Some((remedy, rationale))
}

fn draft_of(candidate: &Candidate, remedy: String, rationale: String, review: &str) -> LessonDraft {
    LessonDraft::new(
        candidate.audience.clone(),
        candidate.root_cause.clone(),
        LessonProvenance::new(candidate.l1_scopes.iter().cloned(), review),
    )
    .remedy(remedy)
    .rationale(rationale)
}

fn adapter(error: DelegateError) -> PassError {
    PassError::Adapter {
        class: error.class(),
        source: Box::new(error),
    }
}

/// The candidates one request holds: at most [`MAX_CANDIDATES`] and [`MAX_REQUEST_BYTES`] of JSON.
/// The rest wait for the next pass.
fn fit(
    candidates: Vec<Candidate>,
    policy: &WirePolicy,
    pass_id: &str,
) -> (Vec<Candidate>, Vec<Candidate>) {
    let mut sent = Vec::new();
    let mut rest = Vec::new();
    let mut room = MAX_REQUEST_BYTES.saturating_sub(
        serde_json::to_vec(&PromotionRequest {
            schema: REQUEST_SCHEMA.to_owned(),
            pass_id: pass_id.to_owned(),
            policy: policy.clone(),
            candidates: Vec::new(),
        })
        .map_or(0, |bytes| bytes.len()),
    );
    for candidate in candidates {
        let size =
            serde_json::to_vec(&WireCandidate::of(&candidate)).map_or(usize::MAX, |b| b.len() + 1);
        if sent.len() < MAX_CANDIDATES && size <= room {
            room -= size;
            sent.push(candidate);
        } else {
            rest.push(candidate);
        }
    }
    (sent, rest)
}

#[async_trait]
impl PromotionPass for A2aPass {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        let mut out = PassReport::new(
            self.local.submit_evidence(input).await?,
            input.next_watermark(),
        );
        let candidates = self.local.candidates(input).await?;
        if candidates.is_empty() {
            // The judge is not even asked.
            return Ok(out);
        }
        let policy = WirePolicy::of(&input.policy);
        // The id depends on every candidate the rule made, so it is stable across a retry.
        let pass_id = self.pass_id(input, &candidates);
        let (sent, rest) = fit(candidates, &policy, &pass_id);
        for candidate in &rest {
            out.deferred
                .push((candidate.promotion_id.clone(), Deferral::NoVerdict));
        }
        let request = PromotionRequest {
            schema: REQUEST_SCHEMA.to_owned(),
            pass_id: pass_id.clone(),
            policy,
            candidates: sent.iter().map(WireCandidate::of).collect(),
        };
        tracing::info!(
            candidates = sent.len(),
            deferred_for_size = rest.len(),
            "asking the delegate to judge the candidates"
        );
        let answer = self.delegate.exchange(&request).await.map_err(adapter)?;
        // The whole answer is checked before the first write.
        let mut judged = validate(&sent, &pass_id, answer, &self.settings).map_err(adapter)?;

        for candidate in sent {
            let id = candidate.promotion_id.clone();
            let draft = match judged.remove(&id.to_string()) {
                None => {
                    out.deferred.push((id, Deferral::NoVerdict));
                    continue;
                }
                Some(Judged::Reject { reason }) => {
                    out.rejected.push((id, reason));
                    continue;
                }
                Some(Judged::SuggestionRefused) => {
                    out.rejected.push((id, SUGGESTION_REFUSED.to_owned()));
                    continue;
                }
                Some(Judged::Defer { reason }) => {
                    out.deferred.push((id, Deferral::Delegate(reason)));
                    continue;
                }
                Some(Judged::Approve { reason }) => {
                    let verdict = Verdict::approve(reason)
                        .map_err(|e| adapter(DelegateError::Answer(report(&e))))?;
                    let Some(draft) = lesson_draft(&candidate, &verdict, DELEGATE_REVIEW) else {
                        out.deferred
                            .push((id, Deferral::Refused("no lesson".to_owned())));
                        continue;
                    };
                    draft
                }
                Some(Judged::ApproveWorded {
                    remedy, rationale, ..
                }) => {
                    // The review records who worded it, and in which pass.
                    draft_of(
                        &candidate,
                        remedy,
                        rationale,
                        &format!("{DELEGATE_REVIEW}:{pass_id}"),
                    )
                }
            };
            match self.memory.record(draft).await {
                Ok(_) => out.promoted.push(id),
                Err(error) if error.is_retryable() => return Err(error.into()),
                Err(error) => out.deferred.push((id, Deferral::Refused(report(&error)))),
            }
        }
        Ok(out)
    }
}
