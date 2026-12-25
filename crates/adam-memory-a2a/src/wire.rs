//! The wire of the extension `https://agents.vymalo.com/a2a/extensions/promotion/v1` (ADR 0096):
//! what the pass sends (`adam.promotion.request/v1`) and what the delegate answers
//! (`adam.promotion.verdicts/v1`), each one `DataPart` of an A2A message or artifact.
//!
//! The request is built from the pass's [`Candidate`]s and holds nothing else of adam: no L1 key,
//! no run, conversation or caller id, no message, no tool output, no repository, path or host, and
//! no token. A candidate's texts were scrubbed and checked when the evidence was stored; the
//! labels of its L1 scopes are the opaque hashes the pass chose. The answer is parsed with
//! `deny_unknown_fields`: free text is never read.

use adam_memory::{Candidate, PromotionPolicy};
use serde::{Deserialize, Serialize};

/// The URI of the extension: a card declares it, a request activates it. It lives with the other
/// extension URIs in `adam-a2a` (slice P4) and is re-exported here, where it always was.
pub use adam_a2a::PROMOTION_EXTENSION;

/// The `schema` of a request.
pub const REQUEST_SCHEMA: &str = "adam.promotion.request/v1";

/// The `schema` of an answer.
pub const VERDICTS_SCHEMA: &str = "adam.promotion.verdicts/v1";

/// The media type of the `DataPart` of a request and of an answer.
pub const MEDIA_TYPE: &str = "application/vnd.adam.promotion+json";

/// The most candidates a request carries. The rest are left to the next pass (deferred).
pub const MAX_CANDIDATES: usize = 64;

/// The most bytes a request's JSON may hold; candidates that would take it over are left to the
/// next pass.
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;

/// The most bytes of an answer that is read.
pub const MAX_ANSWER_BYTES: usize = 256 * 1024;

/// The thresholds the local rule used, so the delegate can judge a candidate against them. The
/// score function itself stays local: only the result, per candidate, is sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WirePolicy {
    /// How far back evidence counted, in seconds.
    #[serde(deserialize_with = "whole::u64")]
    pub window_seconds: u64,
    /// The successes a candidate needed.
    #[serde(deserialize_with = "whole::u32")]
    pub min_successes: u32,
    /// The distinct runs it needed.
    #[serde(deserialize_with = "whole::u32")]
    pub min_runs: u32,
    /// The distinct conversations it needed.
    #[serde(deserialize_with = "whole::u32")]
    pub min_conversations: u32,
    /// The distinct L1 scopes it needed: 1 where the chats of one memory had to agree instead.
    #[serde(deserialize_with = "whole::u32")]
    pub min_l1_scopes: u32,
    /// The least score it needed.
    pub min_score: f64,
    /// How many of the newest outcomes of each record had to hold no failure.
    #[serde(deserialize_with = "whole::u32")]
    pub recent_failures_window: u32,
}

impl WirePolicy {
    /// The thresholds of `policy`.
    #[must_use]
    pub fn of(policy: &PromotionPolicy) -> Self {
        Self {
            window_seconds: policy.window.as_secs(),
            min_successes: policy.min_successes,
            min_runs: policy.min_runs,
            min_conversations: policy.needed_conversations(),
            min_l1_scopes: policy.needed_l1_scopes(),
            min_score: policy.min_score,
            recent_failures_window: u32::try_from(policy.recent_failures_window)
                .unwrap_or(u32::MAX),
        }
    }
}

/// One candidate, as the delegate sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireCandidate {
    /// The idempotency key of the candidate: 64 hexadecimal digits.
    pub promotion_id: String,
    /// The one audience the lesson would be served to.
    pub audience: String,
    /// The scrubbed root cause.
    pub root_cause: String,
    /// The scrubbed remedy.
    pub remedy: String,
    /// Attempts observed as successes.
    #[serde(deserialize_with = "whole::u64")]
    pub successes: u64,
    /// Attempts observed as failures.
    #[serde(deserialize_with = "whole::u64")]
    pub failures: u64,
    /// Distinct runs (a count, never an id).
    #[serde(deserialize_with = "whole::u64")]
    pub runs: u64,
    /// Distinct conversations (a count, never an id).
    #[serde(deserialize_with = "whole::u64")]
    pub conversations: u64,
    /// The opaque labels of the L1 scopes that agreed: `l1:` and 16 hexadecimal digits.
    pub l1_scopes: Vec<String>,
    /// The policy's score of the candidate.
    pub score: f64,
}

impl WireCandidate {
    /// What the delegate is told of `candidate`.
    #[must_use]
    pub fn of(candidate: &Candidate) -> Self {
        Self {
            promotion_id: candidate.promotion_id.to_string(),
            audience: candidate.audience.as_str().to_owned(),
            root_cause: candidate.root_cause.clone(),
            remedy: candidate.remedy.clone(),
            successes: candidate.successes,
            failures: candidate.failures,
            runs: candidate.runs,
            conversations: candidate.conversations,
            l1_scopes: candidate.l1_scopes.clone(),
            score: candidate.score,
        }
    }
}

/// Whole numbers as they cross A2A. A task's or a message's data is a protobuf `Struct`, whose only
/// number is a double, so a count sent as `6` can come back as `6.0`. A whole double is that number; a
/// fraction, a negative number, a value that is not finite or one past 2^53 (where a double stops
/// being exact) is refused, never rounded: a count that is not the one sent is never read as one.
mod whole {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer};

    /// Past 2^53 a double no longer names one whole number.
    const MAX_EXACT: u64 = 1 << 53;

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Number {
        Whole(u64),
        Double(f64),
    }

    pub(super) fn u64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        match Number::deserialize(deserializer)? {
            Number::Whole(whole) => Ok(whole),
            Number::Double(double) => {
                if !double.is_finite()
                    || double < 0.0
                    || double.fract() != 0.0
                    || double > MAX_EXACT as f64
                {
                    return Err(D::Error::custom(format!(
                        "{double} is not a whole number from 0 to 2^53"
                    )));
                }
                // Exact: a whole double no larger than 2^53.
                Ok(double as u64)
            }
        }
    }

    pub(super) fn u32<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
        let whole = u64(deserializer)?;
        u32::try_from(whole).map_err(|_| D::Error::custom(format!("{whole} is past {}", u32::MAX)))
    }
}

/// `adam.promotion.request/v1`: the one `DataPart` the pass sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromotionRequest {
    /// Always [`REQUEST_SCHEMA`].
    pub schema: String,
    /// The pass's id: the answer must name it, and the message id derives from it.
    pub pass_id: String,
    /// The thresholds of the local rule.
    pub policy: WirePolicy,
    /// The candidates to judge.
    pub candidates: Vec<WireCandidate>,
}

/// What a delegate decides of a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    /// Record the lesson.
    Approve,
    /// Do not serve it.
    Reject,
    /// Not now: ask again at the next pass.
    Defer,
}

/// One entry of an answer.
///
/// `remedy` and `rationale` are the amendment of 2026-11-29: an approval may suggest the lesson's
/// text. `root_cause` and `audience` are optional echoes: a delegate that sends them must send the
/// candidate's own, and a different one refuses the suggestion (a delegate can word a lesson, never
/// change what evidence it stands on or who it is served to).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireVerdict {
    /// The candidate this is about: it must be one that was sent, once.
    pub promotion_id: String,
    /// What the delegate decided.
    pub decision: Decision,
    /// Why: required, non-blank, at most 1 KiB.
    pub reason: String,
    /// Suggested remedy (an approval only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
    /// Suggested rationale (an approval only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// The candidate's root cause, if the delegate echoes it (an approval only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_cause: Option<String>,
    /// The candidate's audience, if the delegate echoes it (an approval only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<String>,
}

impl WireVerdict {
    /// A verdict with no suggested text.
    #[must_use]
    pub fn new(
        promotion_id: impl Into<String>,
        decision: Decision,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            promotion_id: promotion_id.into(),
            decision,
            reason: reason.into(),
            remedy: None,
            rationale: None,
            root_cause: None,
            audience: None,
        }
    }

    /// Whether any suggestion field is set.
    #[must_use]
    pub fn has_suggestion(&self) -> bool {
        self.remedy.is_some()
            || self.rationale.is_some()
            || self.root_cause.is_some()
            || self.audience.is_some()
    }
}

/// `adam.promotion.verdicts/v1`: the one `DataPart` of the answer's artifact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromotionVerdicts {
    /// Always [`VERDICTS_SCHEMA`].
    pub schema: String,
    /// The pass's id, as the request gave it.
    pub pass_id: String,
    /// At most one entry per candidate sent.
    pub verdicts: Vec<WireVerdict>,
}

impl PromotionVerdicts {
    /// An answer for `pass_id`.
    #[must_use]
    pub fn new(pass_id: impl Into<String>, verdicts: Vec<WireVerdict>) -> Self {
        Self {
            schema: VERDICTS_SCHEMA.to_owned(),
            pass_id: pass_id.into(),
            verdicts,
        }
    }
}
