//! The same suite, run through an explicit [`Rule`](adam_memory_testkit::Rule): how a host's wrapper
//! of the rule is held to the cases.

use adam_core::Timestamp;
use adam_memory::{
    Audience, Candidate, EvidenceDraft, EvidenceLimits, EvidenceRecord, Lesson, Problem,
    PromotionPolicy,
};
use adam_memory_testkit::Rule;

fn evidence(
    problems: &[Problem],
    audience: &Audience,
    l1_scope: &str,
    policy: &PromotionPolicy,
    limits: &EvidenceLimits,
    now: Timestamp,
) -> Vec<EvidenceDraft> {
    adam_memory::evidence(problems, audience, l1_scope, policy, limits, now)
}

fn candidates(
    records: &[EvidenceRecord],
    lessons: &[Lesson],
    policy: &PromotionPolicy,
    now: Timestamp,
) -> Vec<Candidate> {
    adam_memory::candidates(records, lessons, policy, now)
}

adam_memory_testkit::promotion_conformance!(Rule::new(crate::evidence, crate::candidates));
