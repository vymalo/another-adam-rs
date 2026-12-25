//! The L2 evidence values: what one L1 scope observed of one problem, in counts, and the rules a
//! write to the evidence port obeys.
//!
//! Evidence is what the promotion rule is judged over (ADR 0081 decision 8, ADR 0093 decision 3):
//! each L1 scope submits its own record per problem, and the rule reads every scope's records
//! together. **Nothing in it is ever served to an agent**: only a [`Lesson`](crate::Lesson) the
//! reviewer approved is. An evidence record obeys a lesson's text rules: its root cause and remedy
//! are scrubbed, refused when they still hold the redaction marker, and refused when they name a
//! repository, a path, a URL, a host or an e-mail address, whatever the audience.

use std::fmt;

use adam_core::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::lesson::{body_text, key_text, root_cause_text};
use crate::{
    Audience, MemoryError, MemoryResult, MemoryScope, Outcome, REDACTION_MARKER, Scrubber,
};

/// The identity of a promotion candidate: a hash of the normalised root cause and the audience.
///
/// Every writer computes the same id with [`PromotionId::of`], so evidence about one problem from
/// many L1 scopes meets under one id. The normaliser trims, collapses every run of whitespace to a
/// single space and lowercases, so two spellings of one root cause meet. The hash is the full
/// SHA-256 of `normalised root cause, U+001F, audience`, as 64 lowercase hexadecimal digits.
///
/// An adapter computes it itself in [`prepare_evidence`], from the *scrubbed* root cause, so a
/// caller cannot submit a record under another problem's id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PromotionId(String);

impl PromotionId {
    /// The id of `root_cause` for `audience`.
    #[must_use]
    pub fn of(root_cause: &str, audience: &Audience) -> Self {
        let normalised = root_cause
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let mut hasher = Sha256::new();
        hasher.update(normalised.as_bytes());
        hasher.update([0x1f]);
        hasher.update(audience.as_str().as_bytes());
        Self(
            hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }

    /// The id as text: 64 lowercase hexadecimal digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PromotionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A conversation that taught a problem: what lets a person see where a lesson came from.
///
/// A lesson names only opaque labels, so this link is kept beside it, in the evidence, and a
/// forget takes both. No agent and no reviewer is ever shown it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EvidenceSource {
    /// The conversation's id, as the host knows it.
    pub conversation: String,
    /// The agent that learned it there, where several agents share the memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// When.
    pub at: Timestamp,
}

impl EvidenceSource {
    /// The conversation `conversation`, at `at`.
    #[must_use]
    pub fn new(conversation: impl Into<String>, agent: Option<String>, at: Timestamp) -> Self {
        Self {
            conversation: conversation.into(),
            agent,
            at,
        }
    }
}

/// The evidence a caller submits, before the adapter stamps it.
///
/// It is one L1 scope's current view of one problem: totals over the window the promotion pass
/// looked at, not a delta. The adapter scrubs and checks it, computes the [`PromotionId`] and
/// stamps the time (see [`prepare_evidence`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct EvidenceDraft {
    /// The audience the problem's lesson would be served to.
    pub audience: Audience,
    /// The opaque label of the L1 scope that observed it. Never an L1 key: a key could name a
    /// repository (ADR 0081 decision 5). A key of the record, so never scrubbed.
    pub l1_scope: String,
    /// The problem's short root cause.
    pub root_cause: String,
    /// What was tried; scrubbed.
    pub remedy: String,
    /// Attempts observed as successes in the window.
    pub successes: u32,
    /// Attempts observed as failures in the window.
    pub failures: u32,
    /// Distinct runs among the observed attempts.
    pub runs: u32,
    /// Distinct conversations among the observed attempts.
    pub conversations: u32,
    /// The outcomes of the last attempts observed, newest first, at most
    /// [`EvidenceLimits::last_outcomes`].
    pub last_outcomes: Vec<Outcome>,
    /// When the first attempt of the window was observed.
    pub first_observed: Timestamp,
    /// When the last attempt of the window was observed.
    pub last_observed: Timestamp,
    /// The conversations it came from, newest first, at most [`EvidenceLimits::sources`]. Empty
    /// where the memory is not one holder's: its chats are then nobody's to be shown.
    pub sources: Vec<EvidenceSource>,
}

impl EvidenceDraft {
    /// A draft for `root_cause` in `audience`, observed by the L1 scope labelled `l1_scope`
    /// between `first_observed` and `last_observed`; every count is zero and the remedy is empty.
    #[must_use]
    pub fn new(
        audience: Audience,
        l1_scope: impl Into<String>,
        root_cause: impl Into<String>,
        first_observed: Timestamp,
        last_observed: Timestamp,
    ) -> Self {
        Self {
            audience,
            l1_scope: l1_scope.into(),
            root_cause: root_cause.into(),
            remedy: String::new(),
            successes: 0,
            failures: 0,
            runs: 0,
            conversations: 0,
            last_outcomes: Vec::new(),
            first_observed,
            last_observed,
            sources: Vec::new(),
        }
    }

    /// The conversations it came from, newest first.
    #[must_use]
    pub fn sources(mut self, sources: impl IntoIterator<Item = EvidenceSource>) -> Self {
        self.sources = sources.into_iter().collect();
        self
    }

    /// What was tried.
    #[must_use]
    pub fn remedy(mut self, remedy: impl Into<String>) -> Self {
        self.remedy = remedy.into();
        self
    }

    /// The observed counts: successes and failures, and the distinct runs and conversations they
    /// came from.
    #[must_use]
    pub fn counts(mut self, successes: u32, failures: u32, runs: u32, conversations: u32) -> Self {
        self.successes = successes;
        self.failures = failures;
        self.runs = runs;
        self.conversations = conversations;
        self
    }

    /// The outcomes of the last attempts, newest first.
    #[must_use]
    pub fn last_outcomes(mut self, outcomes: impl IntoIterator<Item = Outcome>) -> Self {
        self.last_outcomes = outcomes.into_iter().collect();
        self
    }
}

/// One L1 scope's evidence about one problem, as stored.
///
/// It is keyed, inside its adapter's [`MemoryScope`], by `(promotion_id, l1_scope)`. A later
/// submission under the same key **replaces** it: a record is that L1 scope's current evidence.
/// Nothing in it is served to an agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EvidenceRecord {
    /// The problem and audience, as a hash of both; see [`PromotionId`].
    pub promotion_id: PromotionId,
    /// The opaque label of the L1 scope that observed the problem.
    pub l1_scope: String,
    /// The audience the problem's lesson would be served to.
    pub audience: Audience,
    /// The scrubbed root cause.
    pub root_cause: String,
    /// The scrubbed remedy.
    pub remedy: String,
    /// Attempts observed as successes in the window.
    pub successes: u32,
    /// Attempts observed as failures in the window.
    pub failures: u32,
    /// Distinct runs among the observed attempts.
    pub runs: u32,
    /// Distinct conversations among the observed attempts.
    pub conversations: u32,
    /// The outcomes of the last attempts observed, newest first.
    pub last_outcomes: Vec<Outcome>,
    /// When the first attempt of the window was observed.
    pub first_observed: Timestamp,
    /// When the last attempt of the window was observed: what [`Evidence::gather`](crate::Evidence::gather)
    /// compares with its `since`.
    pub last_observed: Timestamp,
    /// When the adapter stored this submission.
    pub submitted: Timestamp,
    /// The conversations it came from, newest first. A record from before they were kept has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<EvidenceSource>,
}

/// The bounds an evidence adapter keeps.
///
/// The text caps are a lesson's ([`LessonLimits`](crate::LessonLimits)): 1 KiB a text field and 200
/// characters a root cause (ADR 0081 decision 5). The ADR bounds every list but names neither a
/// record count nor the label's size: this slice's values are 4096 records per [`MemoryScope`] and
/// the field cap for a label. The last outcomes are 3, the window of the promotion rule's "none of
/// the last 3 attempts failed".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EvidenceLimits {
    /// Records one [`MemoryScope`] keeps at most. A submission for a new key over it is refused,
    /// not evicted; replacing a stored record is always allowed.
    pub records_per_scope: usize,
    /// Bytes one text field (the remedy, an audience, a label) keeps at most, after scrubbing for a
    /// text and as given for a key.
    pub field_bytes: usize,
    /// Characters a root cause keeps at most, after scrubbing.
    pub root_cause_chars: usize,
    /// Last outcomes a record keeps at most.
    pub last_outcomes: usize,
    /// Source conversations a record keeps at most.
    pub sources: usize,
}

impl Default for EvidenceLimits {
    fn default() -> Self {
        Self {
            records_per_scope: 4096,
            field_bytes: 1024,
            root_cause_chars: 200,
            last_outcomes: 3,
            sources: 16,
        }
    }
}

/// What an evidence adapter is built with: the injected scrub and the bounds.
///
/// There is no default scrubber on purpose, as for [`LessonSettings`](crate::LessonSettings).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct EvidenceSettings {
    /// The scrub every text passes through before it is stored; keys are never scrubbed.
    pub scrubber: Scrubber,
    /// The bounds every write respects.
    pub limits: EvidenceLimits,
}

impl EvidenceSettings {
    /// The default bounds, scrubbed by `scrubber`.
    #[must_use]
    pub fn new(scrubber: Scrubber) -> Self {
        Self {
            scrubber,
            limits: EvidenceLimits::default(),
        }
    }

    /// The same scrubber with other bounds.
    #[must_use]
    pub fn with_limits(mut self, limits: EvidenceLimits) -> Self {
        self.limits = limits;
        self
    }
}

/// Validate a draft and turn it into the record an adapter stores.
///
/// The half of [`Evidence::submit`](crate::Evidence::submit) that is the **rules**, not the storage,
/// so every adapter enforces the same ones: the root cause and remedy are scrubbed, refused with the
/// redaction marker, refused when they name an address and bounded; the audience and the L1 label
/// are keys (validated and bounded, never scrubbed, and a label that holds the marker is refused);
/// the counts must agree with each other. The promotion id is computed here, from the scrubbed root
/// cause. `now` is the adapter's clock.
///
/// # Errors
///
/// [`MemoryError`] for a draft the rules refuse; nothing is stored.
pub fn prepare_evidence(
    scope: &MemoryScope,
    draft: EvidenceDraft,
    settings: &EvidenceSettings,
    now: Timestamp,
) -> MemoryResult<EvidenceRecord> {
    scope.validate()?;
    let limits = &settings.limits;
    let audience = Audience::new(key_text(
        "audience",
        draft.audience.as_str(),
        limits.field_bytes,
    )?);
    let l1_scope = key_text("evidence l1 scope", &draft.l1_scope, limits.field_bytes)?;
    if l1_scope.contains(REDACTION_MARKER) {
        return Err(MemoryError::Redacted {
            field: "evidence l1 scope",
        });
    }
    let root_cause = root_cause_text(
        &draft.root_cause,
        &settings.scrubber,
        limits.root_cause_chars,
    )?;
    let remedy = body_text(
        "remedy",
        &draft.remedy,
        &settings.scrubber,
        limits.field_bytes,
    )?;
    if draft.last_outcomes.len() > limits.last_outcomes {
        return Err(MemoryError::TooManyOutcomes {
            outcomes: draft.last_outcomes.len(),
            limit: limits.last_outcomes,
        });
    }
    let observed = u64::from(draft.successes) + u64::from(draft.failures);
    if observed == 0 {
        return Err(MemoryError::InconsistentEvidence {
            reason: "no attempt was observed",
        });
    }
    if u64::from(draft.runs) > observed || u64::from(draft.conversations) > observed {
        return Err(MemoryError::InconsistentEvidence {
            reason: "more distinct runs or conversations than observed attempts",
        });
    }
    if draft.runs == 0 || draft.conversations == 0 {
        return Err(MemoryError::InconsistentEvidence {
            reason: "an observed attempt came from at least one run and one conversation",
        });
    }
    if draft.last_outcomes.len() as u64 > observed {
        return Err(MemoryError::InconsistentEvidence {
            reason: "more last outcomes than observed attempts",
        });
    }
    if draft.last_observed < draft.first_observed {
        return Err(MemoryError::InconsistentEvidence {
            reason: "the last observation is before the first",
        });
    }
    if draft.sources.len() > limits.sources {
        return Err(MemoryError::TooManySources {
            sources: draft.sources.len(),
            limit: limits.sources,
        });
    }
    for source in &draft.sources {
        // Ids, so never scrubbed: a scrubbed one would open no conversation.
        for id in std::iter::once(&source.conversation).chain(&source.agent) {
            if key_text("evidence source", id, limits.field_bytes)?.contains(REDACTION_MARKER) {
                return Err(MemoryError::Redacted {
                    field: "evidence source",
                });
            }
        }
    }
    Ok(EvidenceRecord {
        promotion_id: PromotionId::of(&root_cause, &audience),
        l1_scope,
        audience,
        root_cause,
        remedy,
        successes: draft.successes,
        failures: draft.failures,
        runs: draft.runs,
        conversations: draft.conversations,
        last_outcomes: draft.last_outcomes,
        first_observed: draft.first_observed,
        last_observed: draft.last_observed,
        submitted: now,
        sources: draft.sources,
    })
}

/// Order records the way every [`gather`](crate::Evidence::gather) serves them: the freshest last
/// observation first, then by promotion id, then by L1 scope label, so two adapters over one data
/// set answer the same list.
pub fn sort_evidence_freshest_first(records: &mut [EvidenceRecord]) {
    records.sort_by(|a, b| {
        b.last_observed
            .cmp(&a.last_observed)
            .then_with(|| a.promotion_id.cmp(&b.promotion_id))
            .then_with(|| a.l1_scope.cmp(&b.l1_scope))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_spellings_of_one_root_cause_share_an_id() {
        let audience = Audience::new("adam-coder");
        let a = PromotionId::of("  The Lockfile\twas  stale ", &audience);
        let b = PromotionId::of("the lockfile was stale", &audience);
        assert_eq!(a, b);
        assert_eq!(a.as_str().len(), 64);
        assert!(a.as_str().bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn the_audience_is_part_of_the_id() {
        let a = PromotionId::of("the lockfile was stale", &Audience::new("adam-coder"));
        let b = PromotionId::of("the lockfile was stale", &Audience::new("*"));
        assert_ne!(a, b);
    }

    #[test]
    fn the_id_is_the_sha256_of_the_normalised_text_and_the_audience() {
        // echo -n "a b<US>x" | sha256sum, computed independently of this crate.
        let expected = {
            let mut hasher = Sha256::new();
            hasher.update(b"a b\x1fx");
            hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        assert_eq!(
            PromotionId::of(" A   B ", &Audience::new("x")).as_str(),
            expected
        );
    }
}
