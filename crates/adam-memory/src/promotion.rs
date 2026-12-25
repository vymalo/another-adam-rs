//! The promotion rule: two pure functions and the thresholds they read (ADR 0081 decision 8, ADR
//! 0093 decision 4).
//!
//! * [`evidence`] turns **one L1 scope's** problems into [`EvidenceDraft`]s, the counts an L1 scope
//!   sends to L2.
//! * [`candidates`] reads the evidence of **every** L1 scope in L2 and the lessons L2 already holds,
//!   and answers the [`Candidate`]s a reviewer should look at.
//! * [`PromotionPolicy`] is the deployment's thresholds and its [`SuccessScore`], the swappable
//!   success-rate test ([`WilsonLowerBound`] by default, [`wilson_lower_bound`] its function).
//!
//! There is no port here: the rule has no I/O, so it needs no adapter. It takes the time as an
//! argument, reads nothing and writes nothing, so a test needs no database and a deployment tunes it
//! without a code change. `adam-memory-testkit`'s `promotion_conformance!` holds any implementation
//! of it, or a host's wrapper, to the same cases.
//!
//! [`candidates`] holds the rule's text.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_core::Timestamp;
use adam_core::time::span_of;

use crate::validate::names_address;
use crate::{
    Attempt, Audience, EvidenceDraft, EvidenceLimits, EvidenceRecord, EvidenceSource, Lesson,
    LessonState, Outcome, Problem, PromotionId, Provenance, REDACTION_MARKER,
};

/// The z value of a two-sided 95% confidence interval, the default of [`WilsonLowerBound`].
const Z_95: f64 = 1.96;

/// How a group's record of successes becomes one number a policy compares with its minimum: the
/// swappable part of the promotion rule (ADR 0093, amended 2026-11-29).
///
/// `score(successes, total)` is the score of `successes` clean attempts out of `total` observed
/// attempts (`total = successes + failures`, summed over the live records of the group). It
/// answers a number in `0.0..=1.0`, higher is better, and [`candidates`] needs it to be at least
/// [`PromotionPolicy::min_score`].
///
/// A scorer can only relax or tighten **the confidence test**. Every other rule of [`candidates`]
/// holds whatever it answers: one source alone is never a candidate, a failure among the newest
/// outcomes blocks, a lesson blocks, and the thresholds on successes, runs and conversations.
///
/// **Fail closed**: an answer that is NaN, or outside `0.0..=1.0`, makes the group not a
/// candidate (the same as a score under the minimum). Keep the function pure and cheap: it runs
/// once per group that passed the other tests, on every pass.
///
/// To write one, implement the trait and hand it to [`PromotionPolicy::score`]:
///
/// ```
/// use adam_memory::{PromotionPolicy, SuccessScore};
///
/// /// Laplace's rule of succession: (successes + 1) / (total + 2).
/// #[derive(Debug)]
/// struct Laplace;
///
/// impl SuccessScore for Laplace {
///     fn score(&self, successes: u64, total: u64) -> f64 {
///         let s = successes.min(total) as f64;
///         (s + 1.0) / (total as f64 + 2.0)
///     }
/// }
///
/// let policy = PromotionPolicy::default().score(Laplace).min_score(0.8);
/// assert!((policy.score.score(6, 6) - 0.875).abs() < 1e-9);
/// ```
pub trait SuccessScore: Send + Sync + fmt::Debug {
    /// The score of `successes` out of `total` observed attempts, in `0.0..=1.0`.
    fn score(&self, successes: u64, total: u64) -> f64;
}

/// The default [`SuccessScore`]: the lower bound of the Wilson score interval at `z` (see
/// [`wilson_lower_bound`]).
///
/// `z` is 1.96 by default, a two-sided 95% confidence level (1.645 is 90%, 2.576 is 99%). A `z`
/// that is not a finite non-negative number scores 0, so nothing is promoted (fail closed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WilsonLowerBound {
    /// The z value of the Wilson interval.
    pub z: f64,
}

impl WilsonLowerBound {
    /// A Wilson lower bound at `z`.
    #[must_use]
    pub fn new(z: f64) -> Self {
        Self { z }
    }
}

impl Default for WilsonLowerBound {
    fn default() -> Self {
        Self { z: Z_95 }
    }
}

impl SuccessScore for WilsonLowerBound {
    fn score(&self, successes: u64, total: u64) -> f64 {
        wilson_lower_bound(successes, total, self.z)
    }
}

/// A plain success rate, `successes / total`, as a [`SuccessScore`]: no allowance for a small
/// sample, so 3 of 3 scores 1.0. It is 0 for no attempt; `successes` above `total` is read as
/// `total`. Use it to rely on the count thresholds alone for how much evidence is enough.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlainRate;

impl SuccessScore for PlainRate {
    fn score(&self, successes: u64, total: u64) -> f64 {
        if total == 0 {
            return 0.0;
        }
        #[allow(clippy::cast_precision_loss)] // counts far below 2^52
        let rate = successes.min(total) as f64 / total as f64;
        rate.clamp(0.0, 1.0)
    }
}

/// The thresholds of the promotion rule and its success score: the deployment's settings (ADR 0081
/// decision 8, ADR 0093).
///
/// `Default` is the draft of ADR 0081's agent page, "Promotion rule": within 30 days, 5 successes,
/// from 5 runs and 3 conversations, in 2 L1 scopes, a score of at least 0.6 by
/// [`WilsonLowerBound`] at z = 1.96 (95%, this slice's value; the ADR names no confidence level),
/// none of the last 3 attempts failed.
///
/// Note what the defaults mean together: five successes and no failure have a lower bound of
/// 0.5655, below 0.6, so the default needs **six** clean successes (0.6097) or more successes with
/// a few failures. The Wilson bound is the stricter of the two thresholds. The owner kept 6
/// (2026-11-29) and made the score swappable: [`score`](Self::score) takes any [`SuccessScore`].
///
/// # Equality and `Debug`
///
/// A policy is `Clone` (the scorer is shared, an `Arc`) and `Debug` (the scorer prints through its
/// own `Debug`). It is **not** `PartialEq`: two scorers cannot be compared through a trait
/// object. Compare the fields you mean (`policy.min_successes`, ...), or the scorer's results.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PromotionPolicy {
    /// How far back evidence counts. An attempt, or a record, observed before `now - window` counts
    /// for nothing. Default: 30 days.
    pub window: Duration,
    /// Attempts observed as successes, summed over the L1 scopes, a candidate needs at least.
    /// Default: 5.
    pub min_successes: u32,
    /// Distinct runs, summed over the L1 scopes that had a success, a candidate needs at least.
    /// Default: 5.
    pub min_runs: u32,
    /// Distinct conversations, summed over the L1 scopes that had a success, a candidate needs at
    /// least. Default: 3.
    pub min_conversations: u32,
    /// Distinct L1 scopes with at least one success a candidate needs at least. Default: 2. A value
    /// below 2 is read as 2: **one L1 scope alone is never a candidate**, unless
    /// [`sources`](Self::sources) counts chats, which does not read this field.
    pub min_l1_scopes: u32,
    /// What must agree. Default: [`Sources::L1Scopes`].
    pub sources: Sources,
    /// The least [`score`](Self::score) of `successes / (successes + failures)` a candidate has.
    /// Default: 0.6.
    pub min_score: f64,
    /// The success score `min_score` is compared with. Default: [`WilsonLowerBound`] at z = 1.96.
    pub score: Arc<dyn SuccessScore>,
    /// How many of the newest outcomes of each record must hold no failure. Default: 3. 0 turns the
    /// test off. A record carries at most [`EvidenceLimits::last_outcomes`] outcomes, so a value
    /// above that is the same as that limit.
    pub recent_failures_window: usize,
}

impl Default for PromotionPolicy {
    fn default() -> Self {
        Self {
            window: Duration::from_secs(30 * 24 * 60 * 60),
            min_successes: 5,
            min_runs: 5,
            min_conversations: 3,
            min_l1_scopes: 2,
            sources: Sources::L1Scopes,
            min_score: 0.6,
            score: Arc::new(WilsonLowerBound::default()),
            recent_failures_window: 3,
        }
    }
}

impl PromotionPolicy {
    /// How far back evidence counts.
    #[must_use]
    pub fn window(mut self, window: Duration) -> Self {
        self.window = window;
        self
    }

    /// The successes a candidate needs.
    #[must_use]
    pub fn min_successes(mut self, min: u32) -> Self {
        self.min_successes = min;
        self
    }

    /// The distinct runs a candidate needs.
    #[must_use]
    pub fn min_runs(mut self, min: u32) -> Self {
        self.min_runs = min;
        self
    }

    /// The distinct conversations a candidate needs.
    #[must_use]
    pub fn min_conversations(mut self, min: u32) -> Self {
        self.min_conversations = min;
        self
    }

    /// The distinct L1 scopes a candidate needs (never fewer than 2).
    #[must_use]
    pub fn min_l1_scopes(mut self, min: u32) -> Self {
        self.min_l1_scopes = min;
        self
    }

    /// What must agree before a problem is a candidate.
    #[must_use]
    pub fn sources(mut self, sources: Sources) -> Self {
        self.sources = sources;
        self
    }

    /// The L1 scopes with a success a candidate really needs: [`min_l1_scopes`](Self::min_l1_scopes)
    /// and never fewer than 2, or 1 where chats are the sources.
    #[must_use]
    pub fn needed_l1_scopes(&self) -> u32 {
        match self.sources {
            Sources::L1Scopes => self.min_l1_scopes.max(2),
            Sources::Conversations => 1,
        }
    }

    /// The conversations a candidate really needs: [`min_conversations`](Self::min_conversations),
    /// and never fewer than 2 where chats are the sources.
    #[must_use]
    pub fn needed_conversations(&self) -> u32 {
        match self.sources {
            Sources::L1Scopes => self.min_conversations,
            Sources::Conversations => self.min_conversations.max(2),
        }
    }

    /// The least score a candidate has.
    #[must_use]
    pub fn min_score(mut self, min: f64) -> Self {
        self.min_score = min;
        self
    }

    /// The success score, in place of [`WilsonLowerBound`].
    #[must_use]
    pub fn score(mut self, score: impl SuccessScore + 'static) -> Self {
        self.score = Arc::new(score);
        self
    }

    /// How many of the newest outcomes of each record must hold no failure.
    #[must_use]
    pub fn recent_failures_window(mut self, window: usize) -> Self {
        self.recent_failures_window = window;
        self
    }
}

/// What counts as separate proof of a problem: the things that must agree on it.
///
/// Neither rule is ever met by one source alone. Which one fits depends on whose memory it is, so
/// the pass picks it, not the deployment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sources {
    /// L1 scopes: several callers, or several agents, saw the same thing. For a memory that many
    /// share.
    #[default]
    L1Scopes,
    /// The chats of one memory: one person has one L1 scope, so asking for a second would mean
    /// that nothing they meet is ever learned. At least two chats must have seen the remedy
    /// succeed. A chat counts once however many runs it had, and one nobody can name
    /// ([`Provenance::UNNAMED`]) counts for nothing. Of several L1 scopes only the one with the
    /// most chats is read, because one chat may have written to each of them.
    Conversations,
}

/// The lower bound of the Wilson score interval for `successes` out of `total` trials, at `z`.
///
/// `(p + z²/2n - z·√(p(1-p)/n + z²/4n²)) / (1 + z²/n)` with `p = successes / total` and `n = total`.
/// It is the lower end of a confidence interval for the true success rate, so a small sample scores
/// low even when every trial succeeded: 5 of 5 at `z = 1.96` is 0.5655, 10 of 10 is 0.7225.
///
/// It is 0 for no trials, for no success and for a `z` that is not a finite non-negative number.
/// `successes` above `total` is read as `total`. The result is in `0.0..=1.0`.
#[must_use]
pub fn wilson_lower_bound(successes: u64, total: u64, z: f64) -> f64 {
    if total == 0 || successes == 0 || !z.is_finite() || z < 0.0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)] // counts far below 2^52
    let (n, s) = (total as f64, successes.min(total) as f64);
    let p = s / n;
    let z2 = z * z;
    let centre = p + z2 / (2.0 * n);
    let margin = z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt();
    ((centre - margin) / (1.0 + z2 / n)).clamp(0.0, 1.0)
}

/// What a reviewer is asked to judge: one problem, for one audience, that the rule found enough
/// evidence for across L1 scopes.
///
/// It is a value: `candidates` computes it, nothing stores it, and it carries no L1 key (the L1
/// scopes are the opaque labels the evidence came with).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Candidate {
    /// The problem and audience, as a hash of both.
    pub promotion_id: PromotionId,
    /// The one audience the lesson would be served to: the audience of every record it is made of.
    pub audience: Audience,
    /// The root cause, of the freshest record that had a success.
    pub root_cause: String,
    /// The remedy, of the freshest record that had a success.
    pub remedy: String,
    /// Attempts observed as successes, summed over the live records.
    pub successes: u64,
    /// Attempts observed as failures, summed over the live records (of every scope, also one with
    /// no success).
    pub failures: u64,
    /// Distinct runs, summed over the L1 scopes that had a success.
    pub runs: u64,
    /// Distinct conversations, summed over the L1 scopes that had a success (the most of any one
    /// of them where chats are the sources).
    pub conversations: u64,
    /// The labels of the L1 scopes that had a success, sorted: at least two, or at least one where
    /// chats are the sources ([`Sources::Conversations`]).
    pub l1_scopes: Vec<String>,
    /// The policy's [`SuccessScore`] of `successes / (successes + failures)`: in `0.0..=1.0` and at
    /// least the policy's `min_score`.
    pub score: f64,
}

/// One L1 scope's problems as the drafts it sends to L2.
///
/// `problems` are the L1 scope's problems (`SiMemory::recall`), `audience` is the audience their
/// lessons would be served to and `l1_scope` is the opaque label the pass gives this L1 scope (never
/// an L1 key). `limits` are the evidence adapter's bounds. Only the attempts **observed** within
/// `policy.window` count: an attempt no observer stamped counts for neither a success nor a failure,
/// and one observed before `now - window` counts for nothing. A problem with no such attempt yields
/// no draft.
///
/// For each problem (problems whose normalised root causes are equal are one problem, as their
/// [`PromotionId`] is one):
///
/// * `successes` and `failures` count the observed attempts by outcome;
/// * `runs` and `conversations` count the distinct [`Provenance`] runs and conversations of them.
///   Attempts whose conversation nobody can name ([`Provenance::UNNAMED`]) add no conversation, and
///   where chats are the sources ([`Sources::Conversations`]) neither do attempts that failed. A
///   draft with none left says 1, the least `submit` takes, which is never enough by itself where
///   chats are the sources;
/// * `last_outcomes` are the newest observed attempts' outcomes, newest first (by `observed_at`,
///   then `recorded`, then the attempt id), at most [`EvidenceLimits::last_outcomes`];
/// * where chats are the sources, `sources` names the chats that saw a success, newest first, at
///   most [`EvidenceLimits::sources`]; elsewhere it is empty;
/// * `first_observed` and `last_observed` are the earliest and latest `observed_at`;
/// * the root cause is the problem's; the remedy is the **latest successful** attempt's, and the
///   latest attempt's when none succeeded (a remedy that failed is still what was tried), cut to
///   `limits.field_bytes` at a character boundary.
///
/// Every draft satisfies the consistency rules of [`prepare_evidence`](crate::prepare_evidence), so
/// `Evidence::submit` never refuses what this made, given the same bounds: no draft has zero
/// attempts, runs and conversations are between 1 and the attempts, outcomes never outnumber the
/// attempts, and `last_observed >= first_observed`. A text `submit` would refuse is a problem that
/// stays in L1 (ADR 0081 decision 10), so no draft is made for it: a root cause or remedy that
/// names an address or holds the redaction marker, a root cause over `limits.root_cause_chars` or an
/// empty one, and an empty or over-long audience or label. The adapter's scrubber runs again at
/// `submit`; the L1 texts are already scrubbed by the same deployment.
///
/// The drafts come in promotion id order.
#[must_use]
pub fn evidence(
    problems: &[Problem],
    audience: &Audience,
    l1_scope: &str,
    policy: &PromotionPolicy,
    limits: &EvidenceLimits,
    now: Timestamp,
) -> Vec<EvidenceDraft> {
    if !key_is_usable(audience.as_str(), limits) || !key_is_usable(l1_scope, limits) {
        return Vec::new();
    }
    if l1_scope.contains(REDACTION_MARKER) {
        return Vec::new();
    }
    let since = now - span_of(policy.window);
    let mut groups: BTreeMap<PromotionId, Vec<Seen<'_>>> = BTreeMap::new();
    for problem in problems {
        let id = PromotionId::of(&problem.root_cause, audience);
        for attempt in &problem.attempts {
            if let (Some(observation), Some(at)) = (&attempt.observed, attempt.observed_at)
                && at >= since
            {
                groups.entry(id.clone()).or_default().push(Seen {
                    problem,
                    attempt,
                    outcome: observation.outcome,
                    at,
                });
            }
        }
    }
    groups
        .into_values()
        .filter_map(|seen| draft_of(seen, audience, l1_scope, policy.sources, limits))
        .collect()
}

/// One observed attempt inside the window.
struct Seen<'a> {
    problem: &'a Problem,
    attempt: &'a Attempt,
    outcome: Outcome,
    at: Timestamp,
}

/// A key `submit` accepts: not blank and within the byte bound.
fn key_is_usable(key: &str, limits: &EvidenceLimits) -> bool {
    !key.trim().is_empty() && key.len() <= limits.field_bytes
}

fn draft_of(
    mut seen: Vec<Seen<'_>>,
    audience: &Audience,
    l1_scope: &str,
    sources: Sources,
    limits: &EvidenceLimits,
) -> Option<EvidenceDraft> {
    // Oldest first, a total order, so the "newest" below never depends on the input order.
    seen.sort_by(|a, b| {
        (a.at, a.attempt.recorded, &a.attempt.id).cmp(&(b.at, b.attempt.recorded, &b.attempt.id))
    });
    let newest = seen.last()?;
    let first_observed = seen.first()?.at;
    let root_cause = newest.problem.root_cause.clone();
    let remedy = seen
        .iter()
        .rev()
        .find(|s| s.outcome == Outcome::Success)
        .unwrap_or(newest)
        .attempt
        .remedy
        .clone();
    let remedy = cut_at_char_boundary(remedy, limits.field_bytes);
    if root_cause.trim().is_empty()
        || root_cause.chars().count() > limits.root_cause_chars
        || root_cause.contains(REDACTION_MARKER)
        || remedy.contains(REDACTION_MARKER)
        || names_address(&root_cause).is_some()
        || names_address(&remedy).is_some()
    {
        return None;
    }
    let successes = seen
        .iter()
        .filter(|s| s.outcome == Outcome::Success)
        .count();
    let failures = seen.len() - successes;
    let runs: BTreeSet<_> = seen.iter().map(|s| provenance(s).run).collect();
    let conversations: BTreeSet<_> = seen
        .iter()
        .filter(|s| match sources {
            Sources::L1Scopes => true,
            Sources::Conversations => s.outcome == Outcome::Success,
        })
        .map(|s| &provenance(s).conversation)
        .filter(|conversation| *conversation != Provenance::UNNAMED)
        .collect();
    let last_outcomes = seen
        .iter()
        .rev()
        .take(limits.last_outcomes)
        .map(|s| s.outcome);
    Some(
        EvidenceDraft::new(
            audience.clone(),
            l1_scope,
            root_cause,
            first_observed,
            newest.at,
        )
        .remedy(remedy)
        .counts(
            saturating(successes),
            saturating(failures),
            saturating(runs.len()),
            // `submit` refuses a draft with none.
            saturating(conversations.len()).max(1),
        )
        .last_outcomes(last_outcomes)
        .sources(sources_of(&seen, sources, limits)),
    )
}

/// The chats that taught it, once each, the newest first: those whose remedy worked. None where
/// callers are the sources: several people may share such a memory, and none of them may open the
/// others' chats.
fn sources_of(seen: &[Seen<'_>], sources: Sources, limits: &EvidenceLimits) -> Vec<EvidenceSource> {
    let mut found: Vec<EvidenceSource> = Vec::new();
    if sources == Sources::L1Scopes {
        return found;
    }
    // `seen` is oldest first.
    for one in seen.iter().rev().filter(|s| s.outcome == Outcome::Success) {
        let from = provenance(one);
        let known = found
            .iter()
            .any(|s| s.conversation == from.conversation && s.agent == from.agent);
        let usable = |id: &str| key_is_usable(id, limits) && !id.contains(REDACTION_MARKER);
        if !known
            && from.conversation != Provenance::UNNAMED
            && usable(&from.conversation)
            && from.agent.as_deref().is_none_or(usable)
        {
            found.push(EvidenceSource::new(
                &from.conversation,
                from.agent.clone(),
                one.attempt.recorded,
            ));
        }
    }
    found.truncate(limits.sources);
    found
}

fn provenance<'a>(seen: &Seen<'a>) -> &'a Provenance {
    &seen.attempt.provenance
}

fn saturating(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn cut_at_char_boundary(mut text: String, max_bytes: usize) -> String {
    if text.len() > max_bytes {
        let mut end = max_bytes;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// The problems that hold across L1 scopes, from the evidence of every L1 scope and the lessons L2
/// already has.
///
/// `records` are what `Evidence::gather` answered (one `MemoryScope`'s, every L1 scope's), `lessons`
/// are L2's lessons (the active ones from `Memory::recall`; a retired one may be included, it is
/// ignored).
///
/// # The rule
///
/// Let `since = now - window`. A group of records (one [`PromotionId`], so one audience and one
/// normalised root cause) is a [`Candidate`] when **all** of these hold:
///
/// 1. Only the *live* records count: a record is live when its `last_observed >= since`. Of two
///    records with one L1 scope label, only the newest submission counts (so the same evidence twice
///    is one record, whether the store deduplicated it or not).
/// 2. At least `max(min_l1_scopes, 2)` distinct L1 scopes **with at least one success** contributed.
///    One L1 scope alone is never a candidate, whatever its counts. Where chats are the sources
///    ([`Sources::Conversations`]) one L1 scope is enough, and rule 3 needs at least
///    `max(min_conversations, 2)` conversations that saw a success: one chat alone is never a
///    candidate.
/// 3. Summed over the live records: `successes >= min_successes`, and over the scopes that had a
///    success, `runs >= min_runs` and `conversations >= min_conversations`.
/// 4. The policy's [`SuccessScore`] of `successes` out of `successes + failures` (the Wilson lower
///    bound at z = 1.96 by default) is within `0.0..=1.0` and at least `min_score`. A NaN or an
///    out-of-range answer fails this test. Only this test is the scorer's: it never bypasses the
///    others.
/// 5. None of the newest `recent_failures_window` outcomes of **any** live record is a failure (see "The last attempts"
///    below for why the rule is per record).
/// 6. No lesson that is not retired holds the same audience and normalised root cause.
///
/// A lesson's audience is the intersection of its sources' audiences (ADR 0081 decision 10): the
/// promotion id hashes the audience with the root cause, so evidence for two audiences never meets
/// under one id, and the records are grouped by `(promotion id, audience)` besides.
///
/// # The decisions behind it
///
/// * **The window.** A record is live when its `last_observed` is at or after `now - policy.window`
///   (no upper bound: a clock a little ahead of ours is not "outside the window"). A record is its L1
///   scope's totals over the window its pass looked at, and the pass resubmits it each run, so its
///   counts converge on the window; a record whose first observation is older still counts whole
///   until then.
/// * **Duplicates.** Of records with one promotion id, audience and L1 label only one is read, the
///   newest `submitted` (then the latest `last_observed`, then the most attempts): evidence is the
///   L1 scope's current view, never added to itself.
/// * **The last attempts.** A record carries its newest outcomes (newest first) but not when each
///   happened, so outcomes of two L1 scopes cannot be ordered against each other. The rule is
///   therefore conservative: a candidate needs `policy.recent_failures_window` newest outcomes of
///   *every* live record, scopes with no success included, to hold no failure. One scope's recent
///   failure blocks the problem however many successes the others have.
/// * **Scopes, runs, conversations.** A scope counts toward `min_l1_scopes` only with a success. Runs
///   and conversations are summed over those scopes: L1 scopes are keyed by caller, and a run or a
///   conversation belongs to one caller, so the sum is the distinct count. A host that labels one
///   caller's scopes apart, so that one run writes under two labels, over-counts. Where chats are
///   the sources that would let one chat pass for two, so conversations are then not summed: the
///   scope with the most of them is read.
/// * **Lessons.** A lesson blocks a candidate when it is `Active` **or** `Proposed` (served, or
///   awaiting review: either way proposing it again would duplicate it) and has the same
///   [`PromotionId`] as the candidate, that is the same audience and the same root cause after the
///   normaliser (trimmed, whitespace collapsed, lowercased). `Memory` keys a lesson by audience and
///   the exact root cause text; the normalised comparison blocks that and its re-spellings too, so no
///   near-twin of a served lesson is proposed. A `Retired` lesson does not block: its evidence may
///   come back, and recording it revives the lesson.
/// * **The audience.** Records group by `(promotion id, audience)`, so evidence for two audiences
///   never makes one candidate, and a candidate's audience is its records' (ADR 0081 decision 10:
///   the intersection of the sources' audiences, which here is the single audience they share).
/// * **The text.** The root cause and remedy are those of the freshest record (latest
///   `last_observed`, then latest `submitted`, then the greatest L1 label) among the scopes that had
///   a success.
///
/// The candidates come in promotion id order (then audience), so two runs over one data set, in any
/// input order, answer the same list.
#[must_use]
pub fn candidates(
    records: &[EvidenceRecord],
    lessons: &[Lesson],
    policy: &PromotionPolicy,
    now: Timestamp,
) -> Vec<Candidate> {
    let since = now - span_of(policy.window);
    let blocked: BTreeSet<PromotionId> = lessons
        .iter()
        .filter(|lesson| match lesson.state {
            LessonState::Proposed | LessonState::Active => true,
            LessonState::Retired => false,
        })
        .map(|lesson| PromotionId::of(&lesson.root_cause, &lesson.audience))
        .collect();

    let mut newest: BTreeMap<(&PromotionId, &Audience, &str), &EvidenceRecord> = BTreeMap::new();
    for record in records {
        let key = (
            &record.promotion_id,
            &record.audience,
            record.l1_scope.as_str(),
        );
        newest
            .entry(key)
            .and_modify(|held| {
                if supersedes(record, held) {
                    *held = record;
                }
            })
            .or_insert(record);
    }
    let mut groups: BTreeMap<(&PromotionId, &Audience), Vec<&EvidenceRecord>> = BTreeMap::new();
    for record in newest.into_values() {
        if record.last_observed >= since {
            groups
                .entry((&record.promotion_id, &record.audience))
                .or_default()
                .push(record);
        }
    }
    groups
        .into_iter()
        .filter(|((id, _), _)| !blocked.contains(*id))
        .filter_map(|((id, audience), group)| candidate_of(id, audience, &group, policy))
        .collect()
}

/// Whether `record` replaces `held`: the newer submission, then the later observation, then the
/// more attempts.
fn supersedes(record: &EvidenceRecord, held: &EvidenceRecord) -> bool {
    let weight = |r: &EvidenceRecord| u64::from(r.successes) + u64::from(r.failures);
    (record.submitted, record.last_observed, weight(record))
        > (held.submitted, held.last_observed, weight(held))
}

fn candidate_of(
    id: &PromotionId,
    audience: &Audience,
    group: &[&EvidenceRecord],
    policy: &PromotionPolicy,
) -> Option<Candidate> {
    if group
        .iter()
        .any(|r| has_recent_failure(r, policy.recent_failures_window))
    {
        return None;
    }
    let mut with_success: Vec<&EvidenceRecord> =
        group.iter().copied().filter(|r| r.successes > 0).collect();
    if with_success.len() < policy.needed_l1_scopes() as usize {
        return None;
    }
    with_success.sort_by(|a, b| a.l1_scope.cmp(&b.l1_scope));
    let successes: u64 = group.iter().map(|r| u64::from(r.successes)).sum();
    let failures: u64 = group.iter().map(|r| u64::from(r.failures)).sum();
    let runs: u64 = with_success.iter().map(|r| u64::from(r.runs)).sum();
    let of_each = with_success.iter().map(|r| u64::from(r.conversations));
    let conversations: u64 = match policy.sources {
        Sources::L1Scopes => of_each.sum(),
        Sources::Conversations => of_each.max().unwrap_or(0),
    };
    if successes < u64::from(policy.min_successes)
        || runs < u64::from(policy.min_runs)
        || conversations < u64::from(policy.needed_conversations())
    {
        return None;
    }
    let score = policy.score.score(successes, successes + failures);
    if !(0.0..=1.0).contains(&score) || score < policy.min_score {
        return None;
    }
    let freshest = with_success
        .iter()
        .max_by(|a, b| {
            (a.last_observed, a.submitted, &a.l1_scope).cmp(&(
                b.last_observed,
                b.submitted,
                &b.l1_scope,
            ))
        })
        .copied()?;
    Some(Candidate {
        promotion_id: id.clone(),
        audience: audience.clone(),
        root_cause: freshest.root_cause.clone(),
        remedy: freshest.remedy.clone(),
        successes,
        failures,
        runs,
        conversations,
        l1_scopes: with_success.iter().map(|r| r.l1_scope.clone()).collect(),
        score,
    })
}

fn has_recent_failure(record: &EvidenceRecord, window: usize) -> bool {
    record
        .last_outcomes
        .iter()
        .take(window)
        .any(|outcome| *outcome == Outcome::Failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 5e-5
    }

    #[test]
    fn five_of_five_is_not_enough_for_a_bound_of_point_six() {
        // z = 1.96, n = 5, p = 1: z^2 = 3.8416; denominator 1 + 3.8416/5 = 1.76832; centre
        // 1 + 3.8416/10 = 1.38416; margin 1.96 * sqrt(3.8416/100) = 1.96 * 0.196 = 0.38416;
        // (1.38416 - 0.38416) / 1.76832 = 0.565508.
        assert!(close(wilson_lower_bound(5, 5, 1.96), 0.565_508));
    }

    #[test]
    fn six_of_six_clears_point_six() {
        // 1 / (1 + 3.8416/6) = 1 / 1.640267 = 0.609657.
        assert!(close(wilson_lower_bound(6, 6, 1.96), 0.609_657));
    }

    #[test]
    fn ten_of_ten_is_point_seven_two() {
        // 1 / (1 + 3.8416/10) = 1 / 1.38416 = 0.722460.
        assert!(close(wilson_lower_bound(10, 10, 1.96), 0.722_460));
    }

    #[test]
    fn eight_of_ten_is_point_four_nine() {
        // p = 0.8: denominator 1.38416; centre 0.8 + 0.19208 = 0.99208;
        // margin 1.96 * sqrt(0.016 + 0.009604) = 1.96 * 0.160013 = 0.313625;
        // (0.99208 - 0.313625) / 1.38416 = 0.490157.
        assert!(close(wilson_lower_bound(8, 10, 1.96), 0.490_157));
    }

    #[test]
    fn no_success_and_no_trial_score_zero() {
        assert!(wilson_lower_bound(0, 10, 1.96).abs() < f64::EPSILON);
        assert!(wilson_lower_bound(0, 0, 1.96).abs() < f64::EPSILON);
        assert!(wilson_lower_bound(3, 0, 1.96).abs() < f64::EPSILON);
    }

    #[test]
    fn more_successes_than_trials_is_read_as_all_of_them() {
        assert!(close(
            wilson_lower_bound(9, 5, 1.96),
            wilson_lower_bound(5, 5, 1.96)
        ));
    }

    #[test]
    fn a_z_of_zero_is_the_plain_rate_and_a_bad_z_is_zero() {
        assert!(close(wilson_lower_bound(3, 4, 0.0), 0.75));
        assert!(wilson_lower_bound(3, 4, f64::NAN).abs() < f64::EPSILON);
        assert!(wilson_lower_bound(3, 4, -1.0).abs() < f64::EPSILON);
        assert!(wilson_lower_bound(3, 4, f64::INFINITY).abs() < f64::EPSILON);
    }

    #[test]
    fn the_bound_grows_with_the_sample_and_stays_below_one() {
        let mut last = 0.0;
        for n in 1..200_u64 {
            let bound = wilson_lower_bound(n, n, 1.96);
            assert!(bound > last && bound < 1.0, "{n}: {bound}");
            last = bound;
        }
    }

    #[test]
    fn the_wilson_scorer_is_the_function_at_its_z() {
        let default = WilsonLowerBound::default();
        assert!((default.z - 1.96).abs() < f64::EPSILON);
        assert!(close(default.score(6, 6), 0.609_657));
        assert!(close(default.score(10, 10), 0.722_460));
        assert!(close(default.score(8, 10), 0.490_157));
        assert!(close(WilsonLowerBound::new(0.0).score(3, 4), 0.75));
        assert!(WilsonLowerBound::new(f64::NAN).score(3, 4).abs() < f64::EPSILON);
    }

    #[test]
    fn the_plain_rate_is_successes_over_total() {
        assert!(close(PlainRate.score(3, 4), 0.75));
        assert!(close(PlainRate.score(3, 3), 1.0));
        assert!(close(PlainRate.score(9, 5), 1.0));
        assert!(PlainRate.score(0, 0).abs() < f64::EPSILON);
        assert!(PlainRate.score(0, 7).abs() < f64::EPSILON);
    }

    #[test]
    fn the_policy_is_clone_and_debug_with_its_scorer() {
        let policy = PromotionPolicy::default().score(PlainRate).min_score(0.9);
        let copy = policy.clone();
        assert!(close(copy.score.score(1, 2), 0.5));
        assert!(format!("{policy:?}").contains("PlainRate"));
        assert!(format!("{:?}", PromotionPolicy::default()).contains("WilsonLowerBound"));
    }

    #[test]
    fn the_default_policy_is_adr_0081s_draft() {
        let policy = PromotionPolicy::default();
        assert_eq!(policy.window, Duration::from_secs(30 * 86_400));
        assert_eq!(policy.min_successes, 5);
        assert_eq!(policy.min_runs, 5);
        assert_eq!(policy.min_conversations, 3);
        assert_eq!(policy.min_l1_scopes, 2);
        assert!((policy.min_score - 0.6).abs() < f64::EPSILON);
        assert!(close(
            policy.score.score(6, 6),
            wilson_lower_bound(6, 6, 1.96)
        ));
        assert!(close(policy.score.score(5, 5), 0.565_508));
        assert_eq!(policy.recent_failures_window, 3);
    }
}
