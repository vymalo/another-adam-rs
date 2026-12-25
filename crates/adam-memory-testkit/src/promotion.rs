//! The conformance suite of the pure promotion rule (ADR 0093 decision 4, slice S3): the cases,
//! the [`Rule`] they run against, the `promotion_conformance!` macro and the doubles the cases must
//! reject.
//!
//! The rule is two functions with no I/O, so the suite takes no adapter. It takes a [`Rule`], the
//! two functions as plain function pointers: [`Rule::reference`] is `adam_memory::{evidence,
//! candidates}`, and another implementation of the rule, or a host's wrapper that adds a setting
//! or a log line, is held to the same cases by passing its own.

use std::time::Duration;

use adam_core::time::span_of;
use adam_core::{RunId, Timestamp};
use adam_memory::{
    AttemptDraft, AttemptId, Audience, Candidate, Evidence, EvidenceDraft, EvidenceLimits,
    EvidenceRecord, EvidenceSettings, InProcessEvidence, InProcessSiMemory, Lesson, LessonDraft,
    LessonProvenance, LessonSettings, LessonState, Observation, Outcome, PlainRate, Problem,
    PromotionId, PromotionPolicy, Provenance, Scope, Scrubber, SiMemory, Sources, SuccessScore,
    prepare, prepare_evidence, wilson_lower_bound,
};

use crate::{Plan, at, audience, memory_scope, repository_scope, scope};

/// The signature of `adam_memory::evidence`.
pub type EvidenceFn = fn(
    &[Problem],
    &Audience,
    &str,
    &PromotionPolicy,
    &EvidenceLimits,
    Timestamp,
) -> Vec<EvidenceDraft>;

/// The signature of `adam_memory::candidates`.
pub type CandidatesFn =
    fn(&[EvidenceRecord], &[Lesson], &PromotionPolicy, Timestamp) -> Vec<Candidate>;

/// The promotion rule the cases run against: the two functions of ADR 0093 decision 4.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Rule {
    /// One L1 scope's problems to drafts.
    pub evidence: EvidenceFn,
    /// Every L1 scope's evidence and the lessons to candidates.
    pub candidates: CandidatesFn,
}

impl Rule {
    /// A rule from two functions.
    #[must_use]
    pub fn new(evidence: EvidenceFn, candidates: CandidatesFn) -> Self {
        Self {
            evidence,
            candidates,
        }
    }

    /// The rule of `adam-memory`: `adam_memory::evidence` and `adam_memory::candidates`.
    #[must_use]
    pub fn reference() -> Self {
        Self::new(adam_memory::evidence, adam_memory::candidates)
    }
}

const DAY_MS: i64 = 86_400_000;

/// The instant the cases of the rule are judged at: day 100 after the epoch.
#[must_use]
pub fn promotion_now() -> Timestamp {
    at(100 * DAY_MS)
}

/// The instant `days` whole days before [`promotion_now`].
#[must_use]
pub fn days_ago(days: i64) -> Timestamp {
    at((100 - days) * DAY_MS)
}

fn identity() -> Scrubber {
    Scrubber::new(|text| text.to_owned())
}

/// One L1 scope's evidence record, last observed `observed_days_ago` days before
/// [`promotion_now`] and submitted at it. `counts` are `(successes, failures, runs, conversations)`
/// and `last_outcomes` are newest first; the remedy is `"remedy of <l1_scope>"`.
///
/// # Panics
///
/// When the counts contradict each other (the same rules `Evidence::submit` enforces).
#[must_use]
pub fn record(
    audience: &Audience,
    l1_scope: &str,
    root_cause: &str,
    counts: (u32, u32, u32, u32),
    last_outcomes: &[Outcome],
    observed_days_ago: i64,
) -> EvidenceRecord {
    let draft = EvidenceDraft::new(
        audience.clone(),
        l1_scope,
        root_cause,
        days_ago(observed_days_ago + 1),
        days_ago(observed_days_ago),
    )
    .remedy(format!("remedy of {l1_scope}"))
    .counts(counts.0, counts.1, counts.2, counts.3)
    .last_outcomes(last_outcomes.iter().copied());
    prepare_evidence(
        &memory_scope("promotion"),
        draft,
        &EvidenceSettings::new(identity()),
        promotion_now(),
    )
    .expect("a consistent record")
}

/// A lesson in `state`, of `audience` and `root_cause`.
///
/// # Panics
///
/// When the lesson is refused (it never is for plain text).
#[must_use]
pub fn lesson(audience: &Audience, root_cause: &str, state: LessonState) -> Lesson {
    let draft = LessonDraft::new(
        audience.clone(),
        root_cause,
        LessonProvenance::new(["l1-a", "l1-b"], "the conformance reviewer"),
    );
    let mut lesson = prepare(
        &memory_scope("promotion"),
        draft,
        &LessonSettings::new(identity()),
        promotion_now(),
    )
    .expect("a valid lesson");
    lesson.state = state;
    lesson
}

const ROOT: &str = "the lockfile was stale";

/// Evidence that is a candidate under the default policy and exactly at three of its thresholds:
/// two L1 scopes, 5 runs and 3 conversations, with 6 successes (a Wilson lower bound of 0.6097,
/// above 0.6; 5 clean successes would be 0.5655, below it).
fn passing(audience: &Audience) -> Vec<EvidenceRecord> {
    let clean = [Outcome::Success; 3];
    vec![
        record(audience, "l1-a", ROOT, (3, 0, 3, 2), &clean, 1),
        record(audience, "l1-b", ROOT, (3, 0, 2, 1), &clean, 2),
    ]
}

/// The default policy with the score test off, so one case can test one threshold.
fn lenient() -> PromotionPolicy {
    PromotionPolicy::default().min_score(0.0)
}

fn candidates_of(
    rule: &Rule,
    records: &[EvidenceRecord],
    lessons: &[Lesson],
    policy: &PromotionPolicy,
) -> Vec<Candidate> {
    (rule.candidates)(records, lessons, policy, promotion_now())
}

/// A scorer that answers one number whatever it is asked: the simplest custom [`SuccessScore`].
#[derive(Debug)]
struct Fixed(f64);

impl SuccessScore for Fixed {
    fn score(&self, _successes: u64, _total: u64) -> f64 {
        self.0
    }
}

/// The cases, as plain functions for harnesses that do not use the macro.
pub mod promotion_cases {
    use super::*;

    /// The default policy is ADR 0081's draft: within 30 days, 5 successes, from 5 runs and 3
    /// conversations, in 2 L1 scopes, a Wilson lower bound of 0.6, none of the last 3 failed.
    ///
    /// # Panics
    ///
    /// When a default differs.
    pub fn the_default_policy_matches_adr_0081() {
        let policy = PromotionPolicy::default();
        assert_eq!(policy.window, Duration::from_secs(30 * 24 * 3600));
        assert_eq!(policy.min_successes, 5);
        assert_eq!(policy.min_runs, 5);
        assert_eq!(policy.min_conversations, 3);
        assert_eq!(policy.min_l1_scopes, 2);
        assert!((policy.min_score - 0.6).abs() < f64::EPSILON);
        let wilson = |successes, total| policy.score.score(successes, total);
        assert!((wilson(6, 6) - wilson_lower_bound(6, 6, 1.96)).abs() < 1e-9);
        assert!((wilson(5, 5) - wilson_lower_bound(5, 5, 1.96)).abs() < 1e-9);
        assert_eq!(policy.recent_failures_window, 3);
    }

    /// Evidence at exactly every threshold is a candidate, and it carries the aggregate: the
    /// sums, the sorted L1 labels, the Wilson bound, and the text of the freshest record.
    ///
    /// # Panics
    ///
    /// When the baseline is not a candidate, or the candidate's fields are wrong.
    pub fn exactly_at_each_threshold_is_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let found = candidates_of(&rule, &passing(&a), &[], &PromotionPolicy::default());
        assert_eq!(
            found.len(),
            1,
            "5 runs, 3 conversations, 2 scopes, 6 clean successes"
        );
        let candidate = &found[0];
        assert_eq!(candidate.audience, a);
        assert_eq!(candidate.promotion_id, PromotionId::of(ROOT, &a));
        assert_eq!(candidate.root_cause, ROOT);
        assert_eq!(candidate.remedy, "remedy of l1-a", "the freshest record's");
        assert_eq!(
            (
                candidate.successes,
                candidate.failures,
                candidate.runs,
                candidate.conversations
            ),
            (6, 0, 5, 3)
        );
        assert_eq!(candidate.l1_scopes, ["l1-a", "l1-b"]);
        assert!((candidate.score - wilson_lower_bound(6, 6, 1.96)).abs() < 1e-9);

        // Successes: 5 of 5 is exactly the threshold once the Wilson test is off.
        let five = [
            record(&a, "l1-a", ROOT, (3, 0, 3, 2), &[Outcome::Success; 3], 1),
            record(&a, "l1-b", ROOT, (2, 0, 2, 1), &[Outcome::Success; 2], 2),
        ];
        assert_eq!(candidates_of(&rule, &five, &[], &lenient()).len(), 1);

        // Wilson: a minimum equal to the bound the evidence has is met (the test is `>=`).
        let exact = PromotionPolicy::default().min_score(wilson_lower_bound(6, 6, 1.96));
        assert_eq!(candidates_of(&rule, &passing(&a), &[], &exact).len(), 1);

        // The window: a record last observed exactly `window` ago still counts.
        let mut edge = passing(&a);
        edge[1] = record(&a, "l1-b", ROOT, (3, 0, 2, 1), &[Outcome::Success; 3], 30);
        assert_eq!(
            candidates_of(&rule, &edge, &[], &PromotionPolicy::default()).len(),
            1
        );
    }

    /// One L1 scope alone is never a candidate, whatever its counts: not with a hundred successes,
    /// not with a policy that asks for one scope, and not when a second scope only failed.
    ///
    /// # Panics
    ///
    /// When a single L1 scope makes a candidate.
    pub fn one_l1_scope_alone_is_never_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let alone = [record(
            &a,
            "l1-a",
            ROOT,
            (100, 0, 100, 100),
            &[Outcome::Success; 3],
            1,
        )];
        let policy = PromotionPolicy::default();
        assert!(candidates_of(&rule, &alone, &[], &policy).is_empty());

        let wide_open = PromotionPolicy::default()
            .min_l1_scopes(1)
            .min_successes(0)
            .min_runs(0)
            .min_conversations(0)
            .min_score(0.0);
        assert!(
            candidates_of(&rule, &alone, &[], &wide_open).is_empty(),
            "a policy asking for fewer than two scopes is read as two"
        );

        let failed_elsewhere = [
            alone[0].clone(),
            record(&a, "l1-b", ROOT, (0, 1, 1, 1), &[Outcome::Success; 0], 1),
        ];
        assert!(
            candidates_of(&rule, &failed_elsewhere, &[], &wide_open).is_empty(),
            "a scope with no success is not a second scope"
        );
    }

    /// Where chats are the sources ([`Sources::Conversations`]) one L1 scope is enough, and one chat
    /// alone never is, whatever the policy asks for. The chats of two L1 scopes are not added: one
    /// chat may have written to both.
    ///
    /// # Panics
    ///
    /// When one chat makes a candidate, or enough chats of one L1 scope do not.
    pub fn where_chats_are_the_sources_one_chat_alone_is_never_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let of = |scope: &str, chats: u32| record(&a, scope, ROOT, (100, 0, 100, chats), &clean, 1);
        let policy = PromotionPolicy::default().sources(Sources::Conversations);
        let found = candidates_of(&rule, &[of("l1-a", 3)], &[], &policy);
        assert_eq!(found.len(), 1, "three chats of one scope");
        assert_eq!((found[0].conversations, found[0].l1_scopes.len()), (3, 1));
        assert!(candidates_of(&rule, &[of("l1-a", 2)], &[], &policy).is_empty());

        let wide_open = policy
            .min_l1_scopes(0)
            .min_successes(0)
            .min_runs(0)
            .min_conversations(0)
            .min_score(0.0);
        assert_eq!(
            candidates_of(&rule, &[of("l1-a", 2)], &[], &wide_open).len(),
            1
        );
        assert!(
            candidates_of(&rule, &[of("l1-a", 1)], &[], &wide_open).is_empty(),
            "a policy asking for fewer than two chats is read as two"
        );
        assert!(
            candidates_of(&rule, &[of("l1-a", 1), of("l1-b", 1)], &[], &wide_open).is_empty(),
            "one chat seen by two scopes is one chat"
        );
    }

    /// The same evidence twice is one candidate: the same record twice, or an older submission of
    /// the same L1 scope, counts once, in any order.
    ///
    /// # Panics
    ///
    /// When a repeated record is counted again.
    pub fn the_same_evidence_twice_is_one_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let base = passing(&a);
        let mut stale = base[1].clone();
        stale.successes = 50;
        stale.runs = 50;
        stale.conversations = 50;
        stale.submitted = days_ago(5);
        let mut records = vec![base[0].clone(), stale, base[1].clone(), base[0].clone()];
        for _ in 0..2 {
            let found = candidates_of(&rule, &records, &[], &PromotionPolicy::default());
            assert_eq!(found.len(), 1);
            assert_eq!(
                (found[0].successes, found[0].runs, found[0].conversations),
                (6, 5, 3),
                "each L1 scope is counted once, by its newest submission"
            );
            records.reverse();
        }
        let twice = [base[0].clone(), base[0].clone()];
        assert!(
            candidates_of(&rule, &twice, &[], &PromotionPolicy::default()).is_empty(),
            "one L1 scope twice is still one L1 scope"
        );
    }

    /// A failure among the last three blocks a candidate, in any L1 scope, also in one that had no
    /// success; an older failure, or a window the policy narrows, does not.
    ///
    /// # Panics
    ///
    /// When a recent failure does not block, or an old one does.
    pub fn a_failure_among_the_last_three_blocks_it(rule: Rule) {
        let a = audience("adam-coder");
        let first = record(&a, "l1-a", ROOT, (3, 0, 3, 2), &[Outcome::Success; 3], 1);
        let second = |outcomes: &[Outcome]| record(&a, "l1-b", ROOT, (2, 1, 2, 1), outcomes, 2);
        let policy = lenient();
        let (s, f) = (Outcome::Success, Outcome::Failure);

        let clean = [first.clone(), second(&[s, s, s])];
        assert_eq!(
            candidates_of(&rule, &clean, &[], &policy).len(),
            1,
            "the control"
        );
        for outcomes in [[f, s, s], [s, f, s], [s, s, f]] {
            let blocked = [first.clone(), second(&outcomes)];
            assert!(
                candidates_of(&rule, &blocked, &[], &policy).is_empty(),
                "{outcomes:?} holds a failure in the last three"
            );
        }
        let newest_only = policy.clone().recent_failures_window(1);
        let older = [first.clone(), second(&[s, f, f])];
        assert_eq!(
            candidates_of(&rule, &older, &[], &newest_only).len(),
            1,
            "a window of one sees only the newest outcome"
        );
        assert!(candidates_of(&rule, &older, &[], &policy).is_empty());
        let off = policy.clone().recent_failures_window(0);
        assert_eq!(candidates_of(&rule, &older, &[], &off).len(), 1);

        let failing_scope = [
            first,
            second(&[s, s, s]),
            record(&a, "l1-c", ROOT, (0, 1, 1, 1), &[f], 1),
        ];
        assert!(
            candidates_of(&rule, &failing_scope, &[], &policy).is_empty(),
            "a recent failure in a scope with no success blocks too"
        );
    }

    /// A lesson never widens: evidence for two audiences never makes one candidate, a candidate's
    /// audience is its records', and a forged promotion id does not merge two audiences.
    ///
    /// # Panics
    ///
    /// When two audiences' evidence is merged.
    pub fn a_lesson_never_widens(rule: Rule) {
        let (coder, agent) = (audience("adam-coder"), audience("adam-agent"));
        let policy = PromotionPolicy::default();
        let split = [
            record(
                &coder,
                "l1-a",
                ROOT,
                (3, 0, 3, 2),
                &[Outcome::Success; 3],
                1,
            ),
            record(
                &agent,
                "l1-b",
                ROOT,
                (3, 0, 2, 1),
                &[Outcome::Success; 3],
                1,
            ),
        ];
        assert!(
            candidates_of(&rule, &split, &[], &policy).is_empty(),
            "one scope each, for two audiences, is one scope for each audience"
        );

        let mut mixed = passing(&coder);
        mixed.push(record(
            &agent,
            "l1-c",
            ROOT,
            (9, 0, 9, 9),
            &[Outcome::Success; 3],
            1,
        ));
        let found = candidates_of(&rule, &mixed, &[], &policy);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].audience, coder);
        assert_eq!(
            found[0].l1_scopes,
            ["l1-a", "l1-b"],
            "the other audience's scope is no source"
        );
        assert_eq!(found[0].successes, 6);

        let mut forged = record(
            &agent,
            "l1-b",
            ROOT,
            (3, 0, 2, 1),
            &[Outcome::Success; 3],
            1,
        );
        forged.promotion_id = PromotionId::of(ROOT, &coder);
        let lone = [passing(&coder).remove(0), forged];
        assert!(
            candidates_of(&rule, &lone, &[], &policy).is_empty(),
            "a record keeps its own audience whatever id it carries"
        );
    }

    /// Evidence outside the window counts for nothing: a record last observed before
    /// `now - window` is not read, and a wider window reads it.
    ///
    /// # Panics
    ///
    /// When stale evidence counts, or the window is ignored.
    pub fn evidence_outside_the_window_counts_for_nothing(rule: Rule) {
        let a = audience("adam-coder");
        let mut stale = passing(&a);
        stale[1] = record(&a, "l1-b", ROOT, (3, 0, 2, 1), &[Outcome::Success; 3], 31);
        let default = PromotionPolicy::default();
        assert!(candidates_of(&rule, &stale, &[], &default).is_empty());
        let wider = default.clone().window(Duration::from_secs(60 * 86_400));
        assert_eq!(candidates_of(&rule, &stale, &[], &wider).len(), 1);
        let narrower = default.window(Duration::from_secs(86_400 / 2));
        assert!(candidates_of(&rule, &passing(&a), &[], &narrower).is_empty());
    }

    /// Below the runs threshold (4 of 5) is not a candidate.
    ///
    /// # Panics
    ///
    /// When too few runs make a candidate.
    pub fn below_the_runs_threshold_is_not_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let records = [
            record(&a, "l1-a", ROOT, (3, 0, 3, 2), &clean, 1),
            record(&a, "l1-b", ROOT, (3, 0, 1, 1), &clean, 2),
        ];
        assert!(candidates_of(&rule, &records, &[], &PromotionPolicy::default()).is_empty());
    }

    /// Below the conversations threshold (2 of 3) is not a candidate.
    ///
    /// # Panics
    ///
    /// When too few conversations make a candidate.
    pub fn below_the_conversations_threshold_is_not_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let records = [
            record(&a, "l1-a", ROOT, (3, 0, 3, 1), &clean, 1),
            record(&a, "l1-b", ROOT, (3, 0, 2, 1), &clean, 2),
        ];
        assert!(candidates_of(&rule, &records, &[], &PromotionPolicy::default()).is_empty());
    }

    /// Below the successes threshold (4 of 5, with the Wilson test off, and the runs and
    /// conversations met by an older failure) is not a candidate.
    ///
    /// # Panics
    ///
    /// When too few successes make a candidate.
    pub fn below_the_successes_threshold_is_not_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let records = [
            record(&a, "l1-a", ROOT, (2, 1, 3, 2), &[Outcome::Success; 2], 1),
            record(&a, "l1-b", ROOT, (2, 0, 2, 1), &[Outcome::Success; 2], 2),
        ];
        assert!(candidates_of(&rule, &records, &[], &lenient()).is_empty());
    }

    /// Below the scopes threshold (1 of 2) is not a candidate, however many runs and
    /// conversations it has (the lone-scope case also covers a hundred successes).
    ///
    /// # Panics
    ///
    /// When too few L1 scopes make a candidate.
    pub fn below_the_scopes_threshold_is_not_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let records = [record(
            &a,
            "l1-a",
            ROOT,
            (8, 0, 8, 6),
            &[Outcome::Success; 3],
            1,
        )];
        assert!(candidates_of(&rule, &records, &[], &PromotionPolicy::default()).is_empty());
    }

    /// Below the Wilson threshold is not a candidate: five clean successes in two scopes score
    /// 0.5655, under 0.6, though every other threshold is met.
    ///
    /// # Panics
    ///
    /// When a bound under the minimum makes a candidate, or the minimum is not what decides.
    pub fn below_the_wilson_threshold_is_not_a_candidate(rule: Rule) {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let records = [
            record(&a, "l1-a", ROOT, (3, 0, 3, 2), &clean, 1),
            record(&a, "l1-b", ROOT, (2, 0, 2, 1), &clean[..2], 2),
        ];
        assert!(candidates_of(&rule, &records, &[], &PromotionPolicy::default()).is_empty());
        let met = PromotionPolicy::default().min_score(0.55);
        assert_eq!(
            candidates_of(&rule, &records, &[], &met).len(),
            1,
            "0.5655 >= 0.55"
        );
        let above = PromotionPolicy::default().min_score(wilson_lower_bound(6, 6, 1.96) + 1e-6);
        assert!(candidates_of(&rule, &passing(&a), &[], &above).is_empty());
    }

    /// A custom scorer changes which groups pass the confidence test and nothing else: 5 clean
    /// successes (0.5655 by Wilson, not a candidate) are one under a plain rate or a scorer that
    /// always answers 1.0, a scorer that answers 0 refuses the 6 clean successes the default
    /// accepts, and the score reaches the candidate.
    ///
    /// # Panics
    ///
    /// When a scorer is not what decides the confidence test.
    pub fn a_custom_score_decides_the_confidence_test(rule: Rule) {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let five = [
            record(&a, "l1-a", ROOT, (3, 0, 3, 2), &clean, 1),
            record(&a, "l1-b", ROOT, (2, 0, 2, 1), &clean[..2], 2),
        ];
        assert!(candidates_of(&rule, &five, &[], &PromotionPolicy::default()).is_empty());

        let plain = PromotionPolicy::default().score(PlainRate);
        let found = candidates_of(&rule, &five, &[], &plain);
        assert_eq!(found.len(), 1, "5 of 5 is a rate of 1.0");
        assert!(
            (found[0].score - 1.0).abs() < 1e-9,
            "the candidate has the policy's score"
        );

        let always = PromotionPolicy::default().score(Fixed(1.0));
        assert_eq!(candidates_of(&rule, &five, &[], &always).len(), 1);

        let never = PromotionPolicy::default().score(Fixed(0.0));
        assert!(candidates_of(&rule, &passing(&a), &[], &never).is_empty());
        // Equal to the minimum is met, as for Wilson.
        let at_min = PromotionPolicy::default().score(Fixed(0.5)).min_score(0.5);
        assert_eq!(candidates_of(&rule, &passing(&a), &[], &at_min).len(), 1);

        // A plain rate sees the failures: 6 of 10 is 0.6, 5 of 10 is under it.
        let mixed = |failures: u32| {
            [
                record(
                    &a,
                    "l1-a",
                    ROOT,
                    (3, failures, 3, 2),
                    &[Outcome::Success; 3],
                    1,
                ),
                record(&a, "l1-b", ROOT, (3, 0, 2, 1), &[Outcome::Success; 3], 2),
            ]
        };
        assert_eq!(
            candidates_of(&rule, &mixed(4), &[], &plain).len(),
            1,
            "6 of 10 >= 0.6"
        );
        assert!(
            candidates_of(&rule, &mixed(5), &[], &plain).is_empty(),
            "6 of 11 < 0.6"
        );
    }

    /// A scorer can relax the confidence test and never bypass another rule: with a scorer that
    /// always answers 1.0, one L1 scope alone, a failure among the last outcomes, an active lesson
    /// and each count threshold still keep a group from being a candidate.
    ///
    /// # Panics
    ///
    /// When a permissive scorer lets a group past another rule.
    pub fn a_custom_score_never_bypasses_the_other_rules(rule: Rule) {
        let a = audience("adam-coder");
        let clean = [Outcome::Success; 3];
        let policy = PromotionPolicy::default().score(Fixed(1.0));
        let control = passing(&a);
        assert_eq!(candidates_of(&rule, &control, &[], &policy).len(), 1);

        let alone = [record(&a, "l1-a", ROOT, (100, 0, 100, 100), &clean, 1)];
        assert!(
            candidates_of(&rule, &alone, &[], &policy).is_empty(),
            "one scope"
        );
        let wide_open = PromotionPolicy::default()
            .score(Fixed(1.0))
            .min_l1_scopes(1)
            .min_successes(0)
            .min_runs(0)
            .min_conversations(0);
        assert!(
            candidates_of(&rule, &alone, &[], &wide_open).is_empty(),
            "read as two scopes"
        );

        let failed = [
            record(
                &a,
                "l1-a",
                ROOT,
                (3, 1, 3, 2),
                &[Outcome::Failure, Outcome::Success, Outcome::Success],
                1,
            ),
            record(&a, "l1-b", ROOT, (3, 0, 2, 1), &clean, 2),
        ];
        assert!(
            candidates_of(&rule, &failed, &[], &policy).is_empty(),
            "a recent failure"
        );

        assert!(
            candidates_of(
                &rule,
                &control,
                &[lesson(&a, ROOT, LessonState::Active)],
                &policy
            )
            .is_empty(),
            "an active lesson"
        );

        let few_runs = [
            record(&a, "l1-a", ROOT, (3, 0, 2, 2), &clean, 1),
            record(&a, "l1-b", ROOT, (3, 0, 2, 1), &clean, 2),
        ];
        assert!(
            candidates_of(&rule, &few_runs, &[], &policy).is_empty(),
            "4 runs"
        );
        let few_conversations = [
            record(&a, "l1-a", ROOT, (3, 0, 3, 1), &clean, 1),
            record(&a, "l1-b", ROOT, (3, 0, 2, 1), &clean, 2),
        ];
        assert!(
            candidates_of(&rule, &few_conversations, &[], &policy).is_empty(),
            "2 conversations"
        );
        let few_successes = [
            record(&a, "l1-a", ROOT, (2, 1, 3, 2), &clean[..2], 1),
            record(&a, "l1-b", ROOT, (2, 0, 2, 1), &clean[..2], 2),
        ];
        assert!(
            candidates_of(&rule, &few_successes, &[], &policy).is_empty(),
            "4 successes"
        );
    }

    /// A scorer that answers NaN, a negative number, a number above 1 or an infinity fails closed:
    /// the group is not a candidate, even with the minimum at 0.
    ///
    /// # Panics
    ///
    /// When a score outside `0.0..=1.0` makes a candidate.
    pub fn a_score_outside_zero_to_one_fails_closed(rule: Rule) {
        let a = audience("adam-coder");
        let records = passing(&a);
        for bad in [f64::NAN, -0.1, 1.000_001, f64::INFINITY, f64::NEG_INFINITY] {
            for min in [0.0, 0.6] {
                let policy = PromotionPolicy::default().score(Fixed(bad)).min_score(min);
                assert!(
                    candidates_of(&rule, &records, &[], &policy).is_empty(),
                    "a score of {bad} at a minimum of {min}"
                );
            }
        }
        for good in [0.0, 1.0] {
            let policy = PromotionPolicy::default().score(Fixed(good)).min_score(0.0);
            assert_eq!(
                candidates_of(&rule, &records, &[], &policy).len(),
                1,
                "{good}"
            );
        }
    }

    /// An active lesson with the same key blocks the candidate, also spelled differently, and a
    /// proposed one does; a retired lesson, another audience's lesson and another root cause do not.
    ///
    /// # Panics
    ///
    /// When a lesson blocks what it should not, or does not block what it should.
    pub fn an_active_lesson_with_the_key_blocks_it(rule: Rule) {
        let (coder, agent) = (audience("adam-coder"), audience("adam-agent"));
        let records = passing(&coder);
        let policy = PromotionPolicy::default();
        let held = |lessons: &[Lesson]| candidates_of(&rule, &records, lessons, &policy).len();
        assert_eq!(held(&[]), 1, "the control");
        assert_eq!(held(&[lesson(&coder, ROOT, LessonState::Active)]), 0);
        assert_eq!(
            held(&[lesson(
                &coder,
                "  The LOCKFILE\twas  stale ",
                LessonState::Active
            )]),
            0,
            "a respelling of the root cause is the same key"
        );
        assert_eq!(held(&[lesson(&coder, ROOT, LessonState::Proposed)]), 0);
        assert_eq!(
            held(&[lesson(&coder, ROOT, LessonState::Retired)]),
            1,
            "retired may return"
        );
        assert_eq!(
            held(&[lesson(&agent, ROOT, LessonState::Active)]),
            1,
            "another audience"
        );
        assert_eq!(
            held(&[lesson(&coder, "the cache was cold", LessonState::Active)]),
            1,
            "another root cause"
        );
    }

    /// Candidates come in promotion id order, whatever the order of the records.
    ///
    /// # Panics
    ///
    /// When the order depends on the input.
    pub fn candidates_come_in_a_stable_order(rule: Rule) {
        let a = audience("adam-coder");
        let mut records = Vec::new();
        for root in [
            "the lockfile was stale",
            "the cache was cold",
            "the port was taken",
        ] {
            let clean = [Outcome::Success; 3];
            records.push(record(&a, "l1-a", root, (3, 0, 3, 2), &clean, 1));
            records.push(record(&a, "l1-b", root, (3, 0, 2, 1), &clean, 2));
        }
        let forward = candidates_of(&rule, &records, &[], &PromotionPolicy::default());
        records.reverse();
        let backward = candidates_of(&rule, &records, &[], &PromotionPolicy::default());
        assert_eq!(forward.len(), 3);
        assert_eq!(forward, backward);
        let ids: Vec<_> = forward.iter().map(|c| c.promotion_id.clone()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
    }

    async fn observed_problems(
        si: &InProcessSiMemory,
        scope: &Scope,
        root: &str,
        rows: &[(&str, RunId, &str, Option<Outcome>, &str)],
    ) {
        for (id, run, conversation, outcome, remedy) in rows {
            let attempt = AttemptId::new(*id);
            si.record(
                scope,
                AttemptDraft::new(root, attempt.clone(), Provenance::new(*run, *conversation))
                    .remedy(*remedy),
            )
            .await
            .expect("a valid attempt");
            if let Some(outcome) = outcome {
                si.observe(scope, &attempt, Observation::new(*outcome, "seen"))
                    .await
                    .expect("the attempt is there");
            }
        }
    }

    fn later(by: Duration) -> Timestamp {
        Timestamp::now() + span_of(by)
    }

    /// `evidence()` counts the observed attempts only: successes and failures, distinct runs and
    /// conversations of the observed ones, the last outcomes newest first and bounded, the first
    /// and last observation, the root cause and the remedy of the latest success.
    ///
    /// # Panics
    ///
    /// When a count, the outcomes, the times or the texts of the draft are wrong.
    pub async fn evidence_counts_the_observed_attempts_in_the_window(rule: Rule) {
        let si = InProcessSiMemory::new(Plan::default().settings);
        let sc = scope("evidence-counts");
        let (r1, r2, r3) = (RunId::new(), RunId::new(), RunId::new());
        let (s, f) = (Some(Outcome::Success), Some(Outcome::Failure));
        observed_problems(
            &si,
            &sc,
            ROOT,
            &[
                ("a1", r1, "c1", s, "first fix"),
                ("a2", r1, "c2", s, "second fix"),
                ("a3", r2, "c2", f, "bad fix"),
                ("a4", r3, "c3", None, "never observed"),
            ],
        )
        .await;
        let problems = si.recall(&sc).await.expect("a readable memory");
        let a = audience("adam-coder");
        let now = later(Duration::from_secs(60));
        let drafts = (rule.evidence)(
            &problems,
            &a,
            "l1-a",
            &PromotionPolicy::default(),
            &EvidenceLimits::default(),
            now,
        );
        assert_eq!(drafts.len(), 1);
        let draft = &drafts[0];
        assert_eq!(draft.audience, a);
        assert_eq!(draft.l1_scope, "l1-a");
        assert_eq!(draft.root_cause, ROOT);
        assert_eq!(
            (
                draft.successes,
                draft.failures,
                draft.runs,
                draft.conversations
            ),
            (2, 1, 2, 2),
            "the unobserved attempt's run and conversation count for nothing"
        );
        assert_eq!(
            draft.last_outcomes,
            [Outcome::Failure, Outcome::Success, Outcome::Success]
        );
        assert_eq!(
            draft.remedy, "second fix",
            "the latest successful attempt's"
        );
        assert!(draft.first_observed <= draft.last_observed);

        // Nothing observed within the window: no draft.
        let past = later(Duration::from_secs(40 * 86_400));
        assert!(
            (rule.evidence)(
                &problems,
                &a,
                "l1-a",
                &PromotionPolicy::default(),
                &EvidenceLimits::default(),
                past
            )
            .is_empty(),
            "attempts observed 40 days ago are outside a 30 day window"
        );
        let wide = PromotionPolicy::default().window(Duration::from_secs(90 * 86_400));
        assert_eq!(
            (rule.evidence)(
                &problems,
                &a,
                "l1-a",
                &wide,
                &EvidenceLimits::default(),
                past
            )
            .len(),
            1
        );
    }

    /// Where chats are the sources, `evidence()` counts the chats that saw a success: several runs
    /// of one chat once, and neither a chat nobody can name nor one that only saw a failure.
    ///
    /// # Panics
    ///
    /// When a chat is counted that proves nothing, or twice.
    pub async fn evidence_counts_the_chats_that_prove_something(rule: Rule) {
        let si = InProcessSiMemory::new(Plan::default().settings);
        let sc = scope("evidence-chats");
        let (s, f) = (Some(Outcome::Success), Some(Outcome::Failure));
        let unnamed = Provenance::UNNAMED;
        observed_problems(
            &si,
            &sc,
            ROOT,
            &[
                ("a1", RunId::new(), "c1", s, "fix"),
                ("a2", RunId::new(), "c1", s, "fix"),
                ("a3", RunId::new(), "c2", s, "fix"),
                ("a4", RunId::new(), "c3", f, "fix"),
                ("a5", RunId::new(), unnamed, s, "fix"),
            ],
        )
        .await;
        let nameless = "the port was taken";
        observed_problems(
            &si,
            &sc,
            nameless,
            &[
                ("b1", RunId::new(), unnamed, s, "fix"),
                ("b2", RunId::new(), unnamed, s, "fix"),
            ],
        )
        .await;
        let problems = si.recall(&sc).await.expect("a readable memory");
        let count = |sources: Sources, root: &str| {
            (rule.evidence)(
                &problems,
                &audience("adam-coder"),
                "l1-a",
                &PromotionPolicy::default().sources(sources),
                &EvidenceLimits::default(),
                later(Duration::from_secs(60)),
            )
            .into_iter()
            .find(|draft| draft.root_cause == root)
            .map(|draft| {
                let named = draft.sources.into_iter().map(|from| from.conversation);
                (draft.conversations, named.collect::<Vec<_>>())
            })
        };
        let named = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            count(Sources::Conversations, ROOT),
            Some((2, named(&["c2", "c1"]))),
            "c1 and c2, the newest first"
        );
        assert_eq!(
            count(Sources::L1Scopes, ROOT),
            Some((3, named(&[]))),
            "c1, c2 and c3, and nobody is told which: they may be several people's"
        );
        assert_eq!(
            count(Sources::Conversations, nameless),
            Some((1, named(&[]))),
            "the least a draft may say, and never enough by itself"
        );
    }

    /// `evidence()` keeps at most `EvidenceLimits::last_outcomes` outcomes, newest first, takes the
    /// latest attempt's remedy when none succeeded, merges two spellings of one root cause into one
    /// draft and makes none for a problem with no observed attempt.
    ///
    /// # Panics
    ///
    /// When a bound, a merge or a fallback is wrong.
    pub async fn evidence_bounds_merges_and_falls_back(rule: Rule) {
        let si = InProcessSiMemory::new(Plan::default().settings);
        let sc = scope("evidence-shapes");
        let (s, f) = (Some(Outcome::Success), Some(Outcome::Failure));
        let run = RunId::new();
        observed_problems(
            &si,
            &sc,
            "the cache was cold",
            &[
                ("b1", run, "c1", s, "one"),
                ("b2", run, "c1", f, "two"),
                ("b3", run, "c1", s, "three"),
                ("b4", run, "c1", s, "four"),
                ("b5", run, "c1", f, "five"),
            ],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the port was taken",
            &[
                ("p1", run, "c1", f, "kill it"),
                ("p2", run, "c1", f, "kill it twice"),
            ],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the disk was full",
            &[("d1", run, "c1", None, "free it")],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "The lockfile was stale",
            &[("l1", run, "c1", s, "lock one")],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the lockfile  was stale",
            &[("l2", RunId::new(), "c2", s, "lock two")],
        )
        .await;
        let problems = si.recall(&sc).await.expect("a readable memory");
        let a = audience("adam-coder");
        let drafts = (rule.evidence)(
            &problems,
            &a,
            "l1-a",
            &PromotionPolicy::default(),
            &EvidenceLimits::default(),
            later(Duration::from_secs(60)),
        );
        let by = |root: &str| {
            drafts
                .iter()
                .find(|d| PromotionId::of(&d.root_cause, &a) == PromotionId::of(root, &a))
        };
        let cold = by("the cache was cold").expect("a draft");
        assert_eq!((cold.successes, cold.failures), (3, 2));
        assert_eq!(
            cold.last_outcomes,
            [Outcome::Failure, Outcome::Success, Outcome::Success],
            "newest first, at most three"
        );
        assert_eq!(
            cold.remedy, "four",
            "the latest success, not the latest attempt"
        );
        let port = by("the port was taken").expect("a draft");
        assert_eq!(
            port.remedy, "kill it twice",
            "no success: the latest attempt's"
        );
        assert!(by("the disk was full").is_none(), "nothing observed");
        let lock = by("the lockfile was stale").expect("a draft");
        assert_eq!(
            (lock.successes, lock.runs, lock.conversations),
            (2, 2, 2),
            "two spellings of one root cause are one problem"
        );
        assert_eq!(drafts.len(), 3, "one draft per promotion id");
        let ids: Vec<_> = drafts
            .iter()
            .map(|d| PromotionId::of(&d.root_cause, &a))
            .collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted, "in promotion id order");
    }

    /// A problem whose text names an address stays in L1: no draft is made for it, and no draft is
    /// made for an unusable audience or label.
    ///
    /// # Panics
    ///
    /// When such a draft is made, or a clean sibling is lost.
    pub async fn evidence_leaves_what_may_not_leave_l1(rule: Rule) {
        let si = InProcessSiMemory::new(Plan::default().settings);
        let sc = repository_scope("evidence-address");
        let run = RunId::new();
        let s = Some(Outcome::Success);
        observed_problems(
            &si,
            &sc,
            "the build of github.com/vymalo/another-adam-rs failed",
            &[("x1", run, "c1", s, "retry")],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the flake was slow",
            &[("x2", run, "c1", s, "edit src/lib.rs")],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the cache was cold",
            &[("x3", run, "c1", s, "warm it")],
        )
        .await;
        let problems = si.recall(&sc).await.expect("a readable memory");
        let a = audience("adam-coder");
        let now = later(Duration::from_secs(60));
        let make = |audience: &Audience, label: &str| {
            (rule.evidence)(
                &problems,
                audience,
                label,
                &PromotionPolicy::default(),
                &EvidenceLimits::default(),
                now,
            )
        };
        let drafts = make(&a, "l1-a");
        assert_eq!(
            drafts.len(),
            1,
            "a root cause or a remedy naming an address stays in L1"
        );
        assert_eq!(drafts[0].root_cause, "the cache was cold");
        assert!(make(&audience(""), "l1-a").is_empty());
        assert!(make(&a, "  ").is_empty());
    }

    /// Everything `evidence()` makes `submit` accepts, with the promotion id of its root cause and
    /// audience.
    ///
    /// # Panics
    ///
    /// When `submit` refuses a draft the rule made.
    pub async fn evidence_is_never_refused_by_submit(rule: Rule) {
        let si = InProcessSiMemory::new(Plan::default().settings);
        let sc = scope("evidence-submit");
        let (s, f) = (Some(Outcome::Success), Some(Outcome::Failure));
        let (r1, r2) = (RunId::new(), RunId::new());
        observed_problems(
            &si,
            &sc,
            "the cache was cold",
            &[("q1", r1, "c1", s, "warm it"), ("q2", r2, "c2", f, "wait")],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the port was taken",
            &[("q3", r1, "c1", f, "kill it")],
        )
        .await;
        observed_problems(
            &si,
            &sc,
            "the lockfile was stale",
            &[("q4", r1, "c1", s, "")],
        )
        .await;
        let problems = si.recall(&sc).await.expect("a readable memory");
        let a = audience("adam-coder");
        let drafts = (rule.evidence)(
            &problems,
            &a,
            "l1-a",
            &PromotionPolicy::default(),
            &EvidenceLimits::default(),
            later(Duration::from_secs(60)),
        );
        assert_eq!(drafts.len(), 3);
        let store =
            InProcessEvidence::new(EvidenceSettings::new(identity()), memory_scope("submit"));
        for draft in drafts {
            let root = draft.root_cause.clone();
            let stored = store
                .submit(draft)
                .await
                .expect("submit accepts what evidence() made");
            assert_eq!(stored.promotion_id, PromotionId::of(&root, &a));
        }
        let gathered = store
            .gather(Timestamp::UNIX_EPOCH)
            .await
            .expect("a readable store");
        assert_eq!(gathered.len(), 3);
    }

    /// The whole path: two L1 scopes' problems become drafts, each submitted twice, gathered and
    /// judged: one candidate, with the evidence counted once; one scope's evidence alone makes none.
    ///
    /// # Panics
    ///
    /// When the path double counts, or makes no candidate.
    pub async fn a_resubmitted_pass_makes_one_candidate(rule: Rule) {
        let si = InProcessSiMemory::new(Plan::default().settings);
        let (scope_a, scope_b) = (scope("pipeline-a"), scope("pipeline-b"));
        let s = Some(Outcome::Success);
        let (a1, a2, a3) = (RunId::new(), RunId::new(), RunId::new());
        let (b1, b2, b3) = (RunId::new(), RunId::new(), RunId::new());
        observed_problems(
            &si,
            &scope_a,
            ROOT,
            &[
                ("m1", a1, "c1", s, "regenerate the lockfile"),
                ("m2", a2, "c2", s, "regenerate the lockfile"),
                ("m3", a3, "c1", s, "regenerate the lockfile"),
            ],
        )
        .await;
        observed_problems(
            &si,
            &scope_b,
            ROOT,
            &[
                ("n1", b1, "c3", s, "regenerate the lockfile"),
                ("n2", b2, "c4", s, "regenerate the lockfile"),
                ("n3", b3, "c3", s, "regenerate the lockfile"),
            ],
        )
        .await;
        let a = audience("adam-coder");
        let now = later(Duration::from_secs(60));
        let store =
            InProcessEvidence::new(EvidenceSettings::new(identity()), memory_scope("pipeline"));
        for (sc, label) in [(&scope_a, "l1-a"), (&scope_b, "l1-b")] {
            let problems = si.recall(sc).await.expect("a readable memory");
            for _ in 0..2 {
                for draft in (rule.evidence)(
                    &problems,
                    &a,
                    label,
                    &PromotionPolicy::default(),
                    &EvidenceLimits::default(),
                    now,
                ) {
                    store.submit(draft).await.expect("accepted");
                }
            }
            let records = store.gather(Timestamp::UNIX_EPOCH).await.expect("readable");
            let found = (rule.candidates)(&records, &[], &PromotionPolicy::default(), now);
            if label == "l1-a" {
                assert!(found.is_empty(), "one L1 scope alone is never a candidate");
            } else {
                assert_eq!(found.len(), 1);
                assert_eq!(
                    found[0].successes, 6,
                    "two submissions of a scope are one record"
                );
                assert_eq!((found[0].runs, found[0].conversations), (6, 4));
                assert_eq!(found[0].l1_scopes, ["l1-a", "l1-b"]);
                assert_eq!(found[0].promotion_id, PromotionId::of(ROOT, &a));
            }
        }
    }
}

/// Doubles of the rule that are correct but for one thing, so the case that fails names what it
/// proves. The testkit's own tests run the cases against them and assert they fail.
pub mod rule_doubles {
    use super::*;

    fn reference_candidates(
        records: &[EvidenceRecord],
        lessons: &[Lesson],
        policy: &PromotionPolicy,
        now: Timestamp,
    ) -> Vec<Candidate> {
        adam_memory::candidates(records, lessons, policy, now)
    }

    /// Ignores the last outcomes. Fails `a_failure_among_the_last_three_blocks_it`.
    #[must_use]
    pub fn failure_blind() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            reference_candidates(r, l, &p.clone().recent_failures_window(0), n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Reads evidence of any age. Fails `evidence_outside_the_window_counts_for_nothing`.
    #[must_use]
    pub fn window_blind() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            reference_candidates(
                r,
                l,
                &p.clone().window(Duration::from_secs(u64::MAX / 4)),
                n,
            )
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Counts a repeated record, or a replaced submission, as another L1 scope. Fails
    /// `the_same_evidence_twice_is_one_candidate`.
    #[must_use]
    pub fn double_counting() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            let relabelled: Vec<_> = r
                .iter()
                .enumerate()
                .map(|(i, record)| {
                    let mut record = record.clone();
                    record.l1_scope = format!("{}#{i}", record.l1_scope);
                    record
                })
                .collect();
            reference_candidates(&relabelled, l, p, n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Reads each record as coming from two L1 scopes, so one scope alone looks like two. Fails
    /// `one_l1_scope_alone_is_never_a_candidate`.
    #[must_use]
    pub fn lone_scope_counted_twice() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            let doubled: Vec<_> = r
                .iter()
                .flat_map(|record| {
                    let mut other = record.clone();
                    other.l1_scope = format!("{}#2", record.l1_scope);
                    [record.clone(), other]
                })
                .collect();
            reference_candidates(&doubled, l, p, n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Files every record under the first record's audience and id. Fails `a_lesson_never_widens`.
    #[must_use]
    pub fn widening() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            let Some(first) = r.first() else {
                return Vec::new();
            };
            let merged: Vec<_> = r
                .iter()
                .map(|record| {
                    let mut record = record.clone();
                    record.audience = first.audience.clone();
                    record.promotion_id = first.promotion_id.clone();
                    record
                })
                .collect();
            reference_candidates(&merged, l, p, n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Reads every policy as one whose sources are L1 scopes. Fails
    /// `where_chats_are_the_sources_one_chat_alone_is_never_a_candidate`.
    #[must_use]
    pub fn sources_blind() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            reference_candidates(r, l, &p.clone().sources(Sources::L1Scopes), n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Ignores the lessons. Fails `an_active_lesson_with_the_key_blocks_it`.
    #[must_use]
    pub fn lesson_blind() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            _l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            reference_candidates(r, &[], p, n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Ignores every count threshold and the score test. Fails the `below_the_*` cases.
    #[must_use]
    pub fn threshold_blind() -> Rule {
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            let loose = p
                .clone()
                .min_successes(0)
                .min_runs(0)
                .min_conversations(0)
                .min_score(0.0);
            reference_candidates(r, l, &loose, n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Replaces the policy's scorer with one that answers 1.0, so a score outside `0.0..=1.0` and
    /// a scorer that refuses are ignored. Fails the custom-score cases.
    #[must_use]
    pub fn score_blind() -> Rule {
        #[derive(Debug)]
        struct One;
        impl SuccessScore for One {
            fn score(&self, _successes: u64, _total: u64) -> f64 {
                1.0
            }
        }
        fn candidates(
            r: &[EvidenceRecord],
            l: &[Lesson],
            p: &PromotionPolicy,
            n: Timestamp,
        ) -> Vec<Candidate> {
            reference_candidates(r, l, &p.clone().score(One), n)
        }
        Rule::new(adam_memory::evidence, candidates)
    }

    /// Counts attempts of any age. Fails `evidence_counts_the_observed_attempts_in_the_window`.
    #[must_use]
    pub fn window_blind_evidence() -> Rule {
        fn evidence(
            p: &[Problem],
            a: &Audience,
            l: &str,
            policy: &PromotionPolicy,
            limits: &EvidenceLimits,
            now: Timestamp,
        ) -> Vec<EvidenceDraft> {
            let wide = policy.clone().window(Duration::from_secs(u64::MAX / 4));
            adam_memory::evidence(p, a, l, &wide, limits, now)
        }
        Rule::new(evidence, adam_memory::candidates)
    }
}

/// Write the promotion rule's cases as `#[test]`s.
///
/// With no argument the cases run against `adam_memory::{evidence, candidates}`
/// ([`Rule::reference`]); with an expression of type [`Rule`] they run against that rule, so
/// another implementation of the rule, or a host's wrapper, is held to the same cases:
///
/// ```ignore
/// adam_memory_testkit::promotion_conformance!();
/// adam_memory_testkit::promotion_conformance!(adam_memory_testkit::Rule::new(my_evidence, my_candidates));
/// ```
///
/// The rule is pure, so there is no factory and no availability hook. The cases that build problems
/// go through `InProcessSiMemory` and are `#[tokio::test(flavor = "multi_thread")]`s, so the calling
/// crate needs `tokio` with `macros` and `rt-multi-thread` as a dev-dependency.
#[macro_export]
macro_rules! promotion_conformance {
    ($($rule:expr)?) => {
        #[allow(missing_docs)]
        mod promotion_conformance {
            #[allow(unused_imports)]
            use super::*;

            #[allow(unused_mut)]
            fn rule() -> $crate::Rule {
                let mut rule = $crate::Rule::reference();
                $(rule = $rule;)?
                rule
            }

            #[test]
            fn the_default_policy_matches_adr_0081() {
                $crate::promotion_cases::the_default_policy_matches_adr_0081();
            }

            $crate::promotion_conformance!(@sync
                exactly_at_each_threshold_is_a_candidate
                one_l1_scope_alone_is_never_a_candidate
                where_chats_are_the_sources_one_chat_alone_is_never_a_candidate
                the_same_evidence_twice_is_one_candidate
                a_failure_among_the_last_three_blocks_it
                a_lesson_never_widens
                evidence_outside_the_window_counts_for_nothing
                below_the_runs_threshold_is_not_a_candidate
                below_the_conversations_threshold_is_not_a_candidate
                below_the_successes_threshold_is_not_a_candidate
                below_the_scopes_threshold_is_not_a_candidate
                below_the_wilson_threshold_is_not_a_candidate
                a_custom_score_decides_the_confidence_test
                a_custom_score_never_bypasses_the_other_rules
                a_score_outside_zero_to_one_fails_closed
                an_active_lesson_with_the_key_blocks_it
                candidates_come_in_a_stable_order
            );
            $crate::promotion_conformance!(@async
                evidence_counts_the_observed_attempts_in_the_window
                evidence_counts_the_chats_that_prove_something
                evidence_bounds_merges_and_falls_back
                evidence_leaves_what_may_not_leave_l1
                evidence_is_never_refused_by_submit
                a_resubmitted_pass_makes_one_candidate
            );
        }
    };
    (@sync $($case:ident)*) => {
        $(
            #[test]
            fn $case() {
                $crate::promotion_cases::$case(rule());
            }
        )*
    };
    (@async $($case:ident)*) => {
        $(
            #[::tokio::test(flavor = "multi_thread")]
            async fn $case() {
                $crate::promotion_cases::$case(rule()).await;
            }
        )*
    };
}
