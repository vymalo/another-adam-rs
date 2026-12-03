//! The L2 [`Evidence`] port against its reference model (ADR 0095, T6).
//!
//! The [`Model`] is the port's documented contract: a record is keyed, inside the configured scope, by its
//! [`PromotionId`](adam_memory::PromotionId) (the root cause with its whitespace and case folded, and the audience) and
//! the label of the L1 scope that observed it; a submission is that L1 scope's **current** evidence, so a second one for
//! the key replaces the first, counts included; a **new** key in a scope that holds `records_per_scope` records is
//! `EvidenceFull` and writes nothing, while a replacement needs no slot; `gather(since)` answers the scope's records
//! whose last observation is at or after `since`, freshest first, then by promotion id, then by L1 scope label; two
//! configured scopes never see each other's records. Refused texts and inconsistent counts are refused by the port's
//! own [`prepare_evidence`], the call every adapter makes, before anything is read or written.
//!
//! Every time of a record is chosen by the generator except the submission time, which is the adapter's and is not
//! compared.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use adam_core::Timestamp;
use adam_memory::{
    Audience, EvidenceDraft, EvidenceLimits, EvidenceRecord, EvidenceSettings, MemoryScope,
    Outcome, PromotionId, prepare_evidence, sort_evidence_freshest_first,
};
use proptest::prelude::*;

use super::seeds::{Failure, drive, fresh, kind, same};
use crate::{DynEvidence, EvidencePlan, SECRET};

/// Records per scope the properties run with: small, so a sequence meets the limit.
pub const SCOPE_LIMIT: usize = 4;

/// The plan the properties write with: the suite's scrubber and a bound of [`SCOPE_LIMIT`] records per scope.
#[must_use]
pub fn plan() -> EvidencePlan {
    let mut limits = EvidenceLimits::default();
    limits.records_per_scope = SCOPE_LIMIT;
    EvidencePlan::with_limits(EvidencePlan::default().settings.scrubber, limits)
}

/// The reference model of [`Evidence`](adam_memory::Evidence).
#[derive(Debug)]
pub struct Model {
    settings: EvidenceSettings,
    scopes: Vec<MemoryScope>,
    records: Vec<BTreeMap<(PromotionId, String), EvidenceRecord>>,
}

/// A record without the submission time: what a model can predict.
fn strip(mut record: EvidenceRecord) -> EvidenceRecord {
    record.submitted = Timestamp::UNIX_EPOCH;
    record
}

impl Model {
    /// An empty model of adapters configured with `scopes` (named by index).
    #[must_use]
    pub fn new(settings: EvidenceSettings, scopes: Vec<MemoryScope>) -> Self {
        let records = scopes.iter().map(|_| BTreeMap::new()).collect();
        Self {
            settings,
            scopes,
            records,
        }
    }

    /// `submit` on the adapter of scope `scope`.
    ///
    /// # Errors
    ///
    /// The variant name of the refusal.
    pub fn submit(&mut self, scope: usize, draft: EvidenceDraft) -> Result<EvidenceRecord, String> {
        let record = prepare_evidence(
            &self.scopes[scope],
            draft,
            &self.settings,
            Timestamp::UNIX_EPOCH,
        )
        .map_err(|error| kind(&error))?;
        let records = &mut self.records[scope];
        let key = (record.promotion_id.clone(), record.l1_scope.clone());
        if !records.contains_key(&key) && records.len() >= self.settings.limits.records_per_scope {
            return Err("EvidenceFull".to_owned());
        }
        records.insert(key, record.clone());
        Ok(record)
    }

    /// `gather` on the adapter of scope `scope`.
    #[must_use]
    pub fn gather(&self, scope: usize, since: Timestamp) -> Vec<EvidenceRecord> {
        let mut found: Vec<EvidenceRecord> = self.records[scope]
            .values()
            .filter(|r| r.last_observed >= since)
            .cloned()
            .collect();
        sort_evidence_freshest_first(&mut found);
        found
    }
}

/// What a draft gets wrong, if anything. Each refusal is a rule of [`prepare_evidence`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A valid draft.
    None,
    /// A remedy that holds a secret.
    SecretRemedy,
    /// A root cause that names a URL.
    AddressCause,
    /// No attempt observed.
    ZeroObserved,
    /// More runs than observed attempts.
    RunsOverObserved,
    /// No run.
    ZeroRuns,
    /// More last outcomes than the bound.
    TooManyOutcomes,
    /// A last observation before the first.
    LastBeforeFirst,
    /// A blank L1 scope label.
    EmptyLabel,
    /// A blank audience.
    EmptyAudience,
    /// A blank root cause.
    EmptyCause,
}

/// One step of a sequence.
#[derive(Clone, Debug)]
pub enum Op {
    /// `submit` evidence.
    Submit {
        /// Which configured scope (0 or 1).
        scope: u8,
        /// Which audience (0 or 1).
        aud: u8,
        /// Which L1 scope label (0 to 2).
        label: u8,
        /// Which cause (0 to 3; 1 spells cause 0 with other whitespace and case, so it is the same key).
        cause: u8,
        /// Which counts (0 to 4).
        counts: u8,
        /// The first observation, in hours after a base time (0 to 3).
        first: u8,
        /// The hours from the first observation to the last (0 to 3).
        span: u8,
        /// What it gets wrong.
        fault: Fault,
    },
    /// `gather` the records last observed at or after `since` hours after the base time.
    Gather {
        /// Which scope.
        scope: u8,
        /// The hour (0 to 7).
        since: u8,
    },
}

/// The generator of one step.
pub fn op_strategy() -> BoxedStrategy<Op> {
    let fault = prop_oneof![
        30 => Just(Fault::None),
        1 => Just(Fault::SecretRemedy),
        1 => Just(Fault::AddressCause),
        1 => Just(Fault::ZeroObserved),
        1 => Just(Fault::RunsOverObserved),
        1 => Just(Fault::ZeroRuns),
        1 => Just(Fault::TooManyOutcomes),
        1 => Just(Fault::LastBeforeFirst),
        1 => Just(Fault::EmptyLabel),
        1 => Just(Fault::EmptyAudience),
        1 => Just(Fault::EmptyCause),
    ];
    prop_oneof![
        14 => (0u8..2, 0u8..2, 0u8..3, 0u8..4, 0u8..5, 0u8..4, 0u8..4, fault)
            .prop_map(|(scope, aud, label, cause, counts, first, span, fault)| {
                Op::Submit { scope, aud, label, cause, counts, first, span, fault }
            }),
        4 => (0u8..2, 0u8..8).prop_map(|(scope, since)| Op::Gather { scope, since }),
    ]
    .boxed()
}

const BASE: i64 = 1_700_000_000;

fn hour(hours: u8) -> Timestamp {
    Timestamp::from_second(BASE + i64::from(hours) * 3600).expect("a timestamp in range")
}

fn cause_raw(cause: u8) -> &'static str {
    match cause {
        0 => "the lockfile was stale",
        1 => "  The Lockfile\twas  STALE ",
        2 => "the tests time out",
        _ => "the disk was full",
    }
}

fn draft_of(tag: &str, op: &Op) -> Option<EvidenceDraft> {
    let Op::Submit {
        aud,
        label,
        cause,
        counts,
        first,
        span,
        fault,
        ..
    } = op
    else {
        return None;
    };
    let (successes, failures, runs, conversations, outcomes): (u32, u32, u32, u32, &[Outcome]) =
        match counts {
            0 => (3, 0, 3, 2, &[Outcome::Success; 3]),
            1 => (1, 1, 2, 1, &[Outcome::Failure, Outcome::Success]),
            2 => (5, 2, 4, 4, &[]),
            3 => (0, 4, 2, 2, &[Outcome::Failure]),
            _ => (1, 0, 1, 1, &[Outcome::Success]),
        };
    let mut draft = EvidenceDraft::new(
        Audience::new(format!("{tag}-aud{aud}")),
        format!("l1-{label}"),
        cause_raw(*cause),
        hour(*first),
        hour(*first + *span),
    )
    .remedy(format!("regenerate the lockfile ({counts})"))
    .counts(successes, failures, runs, conversations)
    .last_outcomes(outcomes.iter().copied());
    match fault {
        Fault::None => {}
        Fault::SecretRemedy => draft.remedy = format!("the key is {SECRET}"),
        Fault::AddressCause => draft.root_cause = "see https://example.com/page".to_owned(),
        Fault::ZeroObserved => draft = draft.counts(0, 0, 0, 0).last_outcomes([]),
        Fault::RunsOverObserved => draft.runs = draft.successes + draft.failures + 1,
        Fault::ZeroRuns => draft.runs = 0,
        Fault::TooManyOutcomes => draft = draft.last_outcomes([Outcome::Success; 4]),
        Fault::LastBeforeFirst => {
            draft.first_observed = hour(*first + *span + 1);
            draft.last_observed = hour(*first);
        }
        Fault::EmptyLabel => draft.l1_scope = " ".to_owned(),
        Fault::EmptyAudience => draft.audience = Audience::new(" "),
        Fault::EmptyCause => draft.root_cause = " ".to_owned(),
    }
    Some(draft)
}

/// Builds the adapter of one configured scope over the one store of the run.
pub type Make<'a> =
    dyn Fn(EvidencePlan, MemoryScope) -> Pin<Box<dyn Future<Output = DynEvidence>>> + 'a;

async fn gather_step(
    step: usize,
    what: &str,
    adapter: &DynEvidence,
    model: &Model,
    scope: usize,
    since: Timestamp,
) -> Result<(), Failure> {
    let got = adapter.gather(since).await.map_err(|error| Failure {
        step,
        message: format!("{what}: {error:?}"),
    })?;
    same(
        step,
        what,
        &got.into_iter().map(strip).collect::<Vec<_>>(),
        &model
            .gather(scope, since)
            .into_iter()
            .map(strip)
            .collect::<Vec<_>>(),
    )
}

async fn run_case(
    make: &Make<'_>,
    plan: &EvidencePlan,
    seed: u64,
    ops: Vec<Op>,
) -> Result<(), Failure> {
    let tag = fresh(seed);
    let scopes: Vec<MemoryScope> = (0..2)
        .map(|n| MemoryScope::new(format!("{tag}-s{n}")))
        .collect();
    let mut adapters: Vec<DynEvidence> = Vec::new();
    for scope in &scopes {
        adapters.push(make(plan.clone(), scope.clone()).await);
    }
    let mut model = Model::new(plan.settings.clone(), scopes);
    for (step, op) in ops.iter().enumerate() {
        match op {
            Op::Submit { scope, .. } => {
                let s = usize::from(*scope);
                let draft = draft_of(&tag, op).expect("a submission");
                let expected = model.submit(s, draft.clone());
                let got = adapters[s].submit(draft).await;
                match (got, expected) {
                    (Ok(a), Ok(m)) => same(step, &format!("{op:?}"), &strip(a), &strip(m))?,
                    (Err(a), Err(m)) => {
                        same(step, &format!("{op:?}: the refusal"), &kind(&a), &m)?;
                    }
                    (Ok(a), Err(m)) => {
                        return Err(Failure {
                            step,
                            message: format!(
                                "{op:?}: the adapter answered {a:?}; the model refuses with {m}"
                            ),
                        });
                    }
                    (Err(a), Ok(m)) => {
                        return Err(Failure {
                            step,
                            message: format!(
                                "{op:?}: the adapter refused with {a:?}; the model answers {m:?}"
                            ),
                        });
                    }
                }
            }
            Op::Gather { scope, since } => {
                let s = usize::from(*scope);
                gather_step(
                    step,
                    &format!("{op:?}"),
                    &adapters[s],
                    &model,
                    s,
                    hour(*since),
                )
                .await?;
            }
        }
    }
    let step = ops.len();
    for (s, adapter) in adapters.iter().enumerate() {
        gather_step(
            step,
            &format!("the whole of scope {s}"),
            adapter,
            &model,
            s,
            Timestamp::UNIX_EPOCH,
        )
        .await?;
    }
    Ok(())
}

/// Run the property: `ADAM_TEST_CASES` sequences against the adapters `make` builds, each compared with the
/// [`Model`] after every step and at the end.
///
/// `make(plan, scope)` builds the adapter of one configured scope over **one** store; the property builds two. It is
/// called twice per case, and every case names its scopes afresh, so a case needs no cleanup.
///
/// # Panics
///
/// When the adapter and the model disagree, with the shrunk sequence, the seed and the replay line.
pub async fn run(make: &Make<'_>, test_name: &str) {
    let plan = plan();
    drive(
        "evidence_properties",
        test_name,
        op_strategy(),
        |seed, ops| run_case(make, &plan, seed, ops),
    )
    .await;
}

/// Write the property of an L2 [`Evidence`](adam_memory::Evidence) adapter: `evidence_agrees_with_the_model`
/// (ADR 0095, T6).
///
/// `$make` is an `async fn(&EvidencePlan, &MemoryScope) -> DynEvidence`, the one `evidence_conformance!` takes; the
/// adapter must be built with the plan it is given (four records per scope). The optional second path is a
/// `fn() -> bool` whose `false` skips the test.
#[macro_export]
macro_rules! evidence_properties {
    ($make:path $(, $available:path)?) => {
        #[::tokio::test(flavor = "multi_thread")]
        async fn evidence_agrees_with_the_model() {
            $(if !$available() { return; })?
            $crate::stronger::evidence::run(
                &|plan: $crate::EvidencePlan, scope: $crate::MemoryScope| {
                    ::std::boxed::Box::pin(async move { $make(&plan, &scope).await })
                },
                "evidence_agrees_with_the_model",
            )
            .await;
        }
    };
}
