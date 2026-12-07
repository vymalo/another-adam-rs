//! The L1 [`SiMemory`] port against its reference model (ADR 0095, T6).
//!
//! The [`Model`] is the port's documented contract: a scope holds problems keyed by their (scrubbed) root cause, a
//! problem holds attempts in the order they were written; a record whose attempt id the problem already holds is a
//! no-op that answers the problem as it is; a new root cause in a scope that holds `problems_per_scope` problems is
//! `ScopeFull`, a new attempt on a problem that holds `attempts_per_problem` is `ProblemFull`, and a refusal writes
//! nothing; the first observation of an attempt is the record and later ones are ignored; an observation finds its
//! problem by the attempt id alone; a sweep removes the attempts recorded before a time and the problems it leaves
//! empty; a scope answers only its own problems. A refused text is refused before anything is read.
//!
//! The text rules are named by the fault a generated draft carries (a secret, a text over the bound, an address in an
//! agent scope), so the model needs no copy of the scrub. The adapter's clock is its own: a recording time is
//! **learned** from the first answer that carries it, then held to be stable, and a sweep cuts at one of the times
//! learned (or before all of them, or after).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use adam_core::{RunId, Timestamp};
use adam_memory::{
    AttemptDraft, AttemptId, Limits, Observation, Outcome, Problem, Provenance, Scope, Settings,
    SiMemory,
};
use proptest::prelude::*;

use super::seeds::{Failure, drive, fresh, kind, same};
use crate::{DynSiMemory, Plan, SECRET, TOKEN};

/// Problems per scope the properties run with.
pub const SCOPE_LIMIT: usize = 3;
/// Attempts per problem the properties run with.
pub const PROBLEM_LIMIT: usize = 3;

/// The plan the properties write with: the suite's scrubber and the bounds above.
#[must_use]
pub fn plan() -> Plan {
    let mut limits = Limits::default();
    limits.problems_per_scope = SCOPE_LIMIT;
    limits.attempts_per_problem = PROBLEM_LIMIT;
    Plan::with_limits(Plan::default().settings.scrubber, limits)
}

/// One attempt as the model holds it.
#[derive(Clone, Debug)]
struct Held {
    id: String,
    remedy: String,
    rationale: String,
    predicted: String,
    anchors: Vec<String>,
    conversation: String,
    observed: Option<(Outcome, String)>,
    recorded: Option<Timestamp>,
}

/// An attempt without its times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptObs {
    id: String,
    remedy: String,
    rationale: String,
    predicted: String,
    anchors: Vec<String>,
    conversation: String,
    observed: Option<(Outcome, String)>,
    observed_at_set: bool,
}

/// A problem without its times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemObs {
    root_cause: String,
    attempts: Vec<AttemptObs>,
}

impl ProblemObs {
    fn of(problem: &Problem) -> Self {
        Self {
            root_cause: problem.root_cause.clone(),
            attempts: problem
                .attempts
                .iter()
                .map(|a| AttemptObs {
                    id: a.id.as_str().to_owned(),
                    remedy: a.remedy.clone(),
                    rationale: a.rationale.clone(),
                    predicted: a.predicted.clone(),
                    anchors: a.anchors.clone(),
                    conversation: a.provenance.conversation.clone(),
                    observed: a.observed.as_ref().map(|o| (o.outcome, o.detail.clone())),
                    observed_at_set: a.observed_at.is_some(),
                })
                .collect(),
        }
    }
}

/// What a generated record carries, once the scrub has been applied.
#[derive(Clone, Debug)]
pub struct Rec {
    /// The stored root cause.
    pub cause: String,
    /// The attempt id.
    pub id: String,
    /// The stored remedy.
    pub remedy: String,
    /// The stored rationale.
    pub rationale: String,
    /// The stored prediction.
    pub predicted: String,
    /// The stored anchors.
    pub anchors: Vec<String>,
    /// The provenance conversation.
    pub conversation: String,
}

/// The reference model of [`SiMemory`].
#[derive(Debug)]
pub struct Model {
    limits: Limits,
    scopes: Vec<BTreeMap<String, Vec<Held>>>,
}

impl Model {
    /// An empty model of `scopes` scopes written with `limits`.
    #[must_use]
    pub fn new(limits: Limits, scopes: usize) -> Self {
        Self {
            limits,
            scopes: vec![BTreeMap::new(); scopes],
        }
    }

    fn view(problems: &BTreeMap<String, Vec<Held>>, cause: &str) -> ProblemObs {
        ProblemObs {
            root_cause: cause.to_owned(),
            attempts: problems[cause]
                .iter()
                .map(|h| AttemptObs {
                    id: h.id.clone(),
                    remedy: h.remedy.clone(),
                    rationale: h.rationale.clone(),
                    predicted: h.predicted.clone(),
                    anchors: h.anchors.clone(),
                    conversation: h.conversation.clone(),
                    observed: h.observed.clone(),
                    observed_at_set: h.observed.is_some(),
                })
                .collect(),
        }
    }

    /// `record`; `refusal` is the variant the draft's fault earns in this scope, if any.
    ///
    /// # Errors
    ///
    /// The variant name of the refusal.
    pub fn record(
        &mut self,
        scope: usize,
        refusal: Option<&str>,
        rec: &Rec,
    ) -> Result<ProblemObs, String> {
        if let Some(refusal) = refusal {
            return Err(refusal.to_owned());
        }
        let problems = &mut self.scopes[scope];
        if let Some(attempts) = problems.get(&rec.cause) {
            if attempts.iter().any(|h| h.id == rec.id) {
                return Ok(Self::view(problems, &rec.cause));
            }
            if attempts.len() >= self.limits.attempts_per_problem {
                return Err("ProblemFull".to_owned());
            }
        } else if problems.len() >= self.limits.problems_per_scope {
            return Err("ScopeFull".to_owned());
        }
        problems.entry(rec.cause.clone()).or_default().push(Held {
            id: rec.id.clone(),
            remedy: rec.remedy.clone(),
            rationale: rec.rationale.clone(),
            predicted: rec.predicted.clone(),
            anchors: rec.anchors.clone(),
            conversation: rec.conversation.clone(),
            observed: None,
            recorded: None,
        });
        Ok(Self::view(problems, &rec.cause))
    }

    /// `observe`; `stored` is the observation as stored, `refusal` what its fault earns.
    ///
    /// # Errors
    ///
    /// The variant name of the refusal.
    pub fn observe(
        &mut self,
        scope: usize,
        refusal: Option<&str>,
        id: &str,
        stored: (Outcome, String),
    ) -> Result<ProblemObs, String> {
        if let Some(refusal) = refusal {
            return Err(refusal.to_owned());
        }
        let problems = &mut self.scopes[scope];
        let cause = problems
            .iter()
            .find(|(_, attempts)| attempts.iter().any(|h| h.id == id))
            .map(|(cause, _)| cause.clone())
            .ok_or_else(|| "AttemptNotFound".to_owned())?;
        if let Some(held) = problems
            .get_mut(&cause)
            .and_then(|attempts| attempts.iter_mut().find(|h| h.id == id))
            .filter(|h| h.observed.is_none())
        {
            held.observed = Some(stored);
        }
        Ok(Self::view(problems, &cause))
    }

    /// The scope's problems, by root cause.
    #[must_use]
    pub fn recall(&self, scope: usize) -> Vec<ProblemObs> {
        self.scopes[scope]
            .keys()
            .map(|cause| Self::view(&self.scopes[scope], cause))
            .collect()
    }

    /// `sweep`: the attempts recorded before `before` go, and the problems they leave empty.
    pub fn sweep(&mut self, scope: usize, before: Timestamp) -> u64 {
        let mut removed = 0_u64;
        self.scopes[scope].retain(|_, attempts| {
            let kept = attempts.len();
            attempts.retain(|h| h.recorded.is_none_or(|t| t >= before));
            removed += (kept - attempts.len()) as u64;
            !attempts.is_empty()
        });
        removed
    }

    /// The time the adapter recorded attempt `id` at, learned once.
    pub fn learn(&mut self, scope: usize, id: &str, at: Timestamp) {
        for held in self.scopes[scope].values_mut().flatten() {
            if held.id == id && held.recorded.is_none() {
                held.recorded = Some(at);
            }
        }
    }

    /// The recording times of the scope's attempts, ascending and distinct.
    #[must_use]
    pub fn recorded(&self, scope: usize) -> Vec<Timestamp> {
        let mut times: Vec<Timestamp> = self.scopes[scope]
            .values()
            .flatten()
            .filter_map(|h| h.recorded)
            .collect();
        times.sort();
        times.dedup();
        times
    }

    fn known(&self, scope: usize, id: &str) -> Option<Timestamp> {
        self.scopes[scope]
            .values()
            .flatten()
            .find(|h| h.id == id)
            .and_then(|h| h.recorded)
    }
}

/// What a generated record gets wrong, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A valid draft.
    None,
    /// A remedy that holds a secret: `Redacted`.
    SecretRemedy,
    /// A prediction over the byte bound: `TooManyBytes`.
    LongPrediction,
    /// A blank root cause: `EmptyField`.
    EmptyCause,
    /// A blank attempt id: `EmptyField`.
    EmptyId,
    /// A blank conversation: `EmptyField`.
    EmptyConversation,
    /// A remedy that names a URL: `NamesAddress` in an agent scope, kept in a repository scope.
    AddressRemedy,
    /// More anchors than the bound: `TooManyAnchors`.
    TooManyAnchors,
}

/// What an observation gets wrong, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObsFault {
    /// A valid observation.
    None,
    /// A detail that holds a secret: `Redacted`.
    Secret,
    /// A detail that names a URL: `NamesAddress` in an agent scope, kept in a repository scope.
    Address,
}

/// Where a sweep cuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// Before every attempt: nothing goes.
    Past,
    /// After every attempt: all go.
    Future,
    /// At the k-th recording time the model has learned (modulo how many): older attempts go.
    At(u8),
}

/// One step of a sequence.
#[derive(Clone, Debug)]
pub enum Op {
    /// `record` attempt `n` of cause `cause` in scope `scope`.
    Record {
        /// Scope 0 and 1 are agent scopes, 2 a repository scope.
        scope: u8,
        /// Cause 0 to 3 are plain, 4 and 5 share a prefix of more than forty characters, 6 spells cause 0 with a token the scrub removes.
        cause: u8,
        /// The attempt number in the cause (0 to 3): the attempt id.
        n: u8,
        /// Which body (0 to 2).
        body: u8,
        /// What it gets wrong.
        fault: Fault,
    },
    /// `observe` attempt `n` of cause `cause`.
    Observe {
        /// Which scope.
        scope: u8,
        /// Which cause.
        cause: u8,
        /// Which attempt.
        n: u8,
        /// A success, or a failure.
        success: bool,
        /// What the detail gets wrong.
        fault: ObsFault,
    },
    /// `recall` a scope.
    Recall {
        /// Which scope.
        scope: u8,
    },
    /// `sweep` a scope.
    Sweep {
        /// Which scope.
        scope: u8,
        /// Where it cuts.
        cut: Cut,
    },
}

/// The generator of one step.
pub fn op_strategy() -> BoxedStrategy<Op> {
    let fault = prop_oneof![
        30 => Just(Fault::None),
        1 => Just(Fault::SecretRemedy),
        1 => Just(Fault::LongPrediction),
        1 => Just(Fault::EmptyCause),
        1 => Just(Fault::EmptyId),
        1 => Just(Fault::EmptyConversation),
        2 => Just(Fault::AddressRemedy),
        1 => Just(Fault::TooManyAnchors),
    ];
    let obs_fault = prop_oneof![
        10 => Just(ObsFault::None),
        1 => Just(ObsFault::Secret),
        2 => Just(ObsFault::Address),
    ];
    let cut = prop_oneof![
        1 => Just(Cut::Past),
        1 => Just(Cut::Future),
        4 => (0u8..8).prop_map(Cut::At),
    ];
    prop_oneof![
        14 => (0u8..3, 0u8..7, 0u8..4, 0u8..3, fault)
            .prop_map(|(scope, cause, n, body, fault)| Op::Record { scope, cause, n, body, fault }),
        6 => (0u8..3, 0u8..7, 0u8..4, any::<bool>(), obs_fault)
            .prop_map(|(scope, cause, n, success, fault)| Op::Observe { scope, cause, n, success, fault }),
        3 => (0u8..3).prop_map(|scope| Op::Recall { scope }),
        2 => (0u8..3, cut).prop_map(|(scope, cut)| Op::Sweep { scope, cut }),
    ]
    .boxed()
}

const LONG_PREFIX: &str = "a root cause whose first forty characters are shared by two problems:";

fn cause_raw(cause: u8) -> String {
    match cause {
        0..=3 => format!("cause {cause}"),
        4 => format!("{LONG_PREFIX} x"),
        5 => format!("{LONG_PREFIX} y"),
        _ => format!("cause {TOKEN}0"),
    }
}

fn cause_stored(cause: u8) -> String {
    cause_raw(cause).replace(TOKEN, "")
}

/// An attempt id belongs to one cause (the alias is cause 0) and one number, as a call id belongs to one run.
fn id_of(tag: &str, cause: u8, n: u8) -> String {
    let canonical = if cause == 6 { 0 } else { cause };
    format!("{tag}/c{canonical}/n{n}")
}

fn scope_of(tag: &str, index: u8) -> Scope {
    match index {
        0 | 1 => Scope::agent("conformance", "caller", format!("{tag}-a{index}")),
        _ => Scope::repository(
            "conformance",
            "caller",
            format!("{tag}-r"),
            adam_memory::Repository::new("github.com", "vymalo", "another-adam-rs"),
        ),
    }
}

const ADDRESS: &str = "see https://example.com/page";

fn refusal_of(fault: Fault, agent_scope: bool) -> Option<&'static str> {
    match fault {
        Fault::None => None,
        Fault::SecretRemedy => Some("Redacted"),
        Fault::LongPrediction => Some("TooManyBytes"),
        Fault::EmptyCause | Fault::EmptyId | Fault::EmptyConversation => Some("EmptyField"),
        Fault::AddressRemedy => agent_scope.then_some("NamesAddress"),
        Fault::TooManyAnchors => Some("TooManyAnchors"),
    }
}

/// The draft and what the model stores for it.
fn build(tag: &str, op: &Op) -> Option<(AttemptDraft, Rec)> {
    let Op::Record {
        cause,
        n,
        body,
        fault,
        ..
    } = op
    else {
        return None;
    };
    let id = id_of(tag, *cause, *n);
    let conversation = format!("conversation-{n}");
    let remedy = match body {
        0 => "restart the worker".to_owned(),
        1 => format!("regenerate the {TOKEN} lockfile"),
        _ => String::new(),
    };
    let anchors: Vec<String> = if *body == 2 {
        vec!["the manifest".to_owned()]
    } else {
        Vec::new()
    };
    let mut draft = AttemptDraft::new(
        cause_raw(*cause),
        AttemptId::new(id.clone()),
        Provenance::new(RunId::new(), conversation.clone()),
    )
    .remedy(remedy.clone())
    .rationale(format!("the lease had expired ({body})"))
    .predicted("the run resumes")
    .anchors(anchors.clone());
    let mut rec = Rec {
        cause: cause_stored(*cause),
        id,
        remedy: remedy.replace(TOKEN, ""),
        rationale: format!("the lease had expired ({body})"),
        predicted: "the run resumes".to_owned(),
        anchors,
        conversation,
    };
    match fault {
        Fault::None => {}
        Fault::SecretRemedy => draft.remedy = format!("the key is {SECRET}"),
        Fault::LongPrediction => draft.predicted = "x".repeat(2048),
        Fault::EmptyCause => draft.root_cause = " ".to_owned(),
        Fault::EmptyId => draft.id = AttemptId::new(" "),
        Fault::EmptyConversation => draft.provenance.conversation = " ".to_owned(),
        Fault::AddressRemedy => {
            draft.remedy = ADDRESS.to_owned();
            rec.remedy = ADDRESS.to_owned();
        }
        Fault::TooManyAnchors => draft.anchors = (0..40).map(|k| format!("anchor {k}")).collect(),
    }
    Some((draft, rec))
}

/// Builds the adapter of one run: every scope of a case lives in it.
pub type Make<'a> = dyn Fn(Plan) -> Pin<Box<dyn Future<Output = DynSiMemory>>> + 'a;

fn check_problem(
    step: usize,
    scope: usize,
    model: &mut Model,
    problem: &Problem,
) -> Result<(), Failure> {
    if problem.updated < problem.created {
        return Err(Failure {
            step,
            message: format!("{:?}: `updated` is before `created`", problem.root_cause),
        });
    }
    for attempt in &problem.attempts {
        match model.known(scope, attempt.id.as_str()) {
            Some(known) if known != attempt.recorded => {
                return Err(Failure {
                    step,
                    message: format!(
                        "attempt {}: `recorded` moved from {known} to {}",
                        attempt.id, attempt.recorded
                    ),
                });
            }
            Some(_) => {}
            None => model.learn(scope, attempt.id.as_str(), attempt.recorded),
        }
    }
    Ok(())
}

fn answer(
    step: usize,
    what: &str,
    scope: usize,
    model: &mut Model,
    adapter: Result<Problem, adam_memory::MemoryError>,
    expected: Result<ProblemObs, String>,
) -> Result<(), Failure> {
    match (adapter, expected) {
        (Ok(a), Ok(m)) => {
            check_problem(step, scope, model, &a)?;
            same(step, what, &ProblemObs::of(&a), &m)
        }
        (Err(a), Err(m)) => same(step, &format!("{what}: the refusal"), &kind(&a), &m),
        (Ok(a), Err(m)) => Err(Failure {
            step,
            message: format!("{what}: the adapter answered {a:?}; the model refuses with {m}"),
        }),
        (Err(a), Ok(m)) => Err(Failure {
            step,
            message: format!("{what}: the adapter refused with {a:?}; the model answers {m:?}"),
        }),
    }
}

async fn recall_step(
    step: usize,
    adapter: &DynSiMemory,
    model: &mut Model,
    scope: usize,
    scope_key: &Scope,
) -> Result<(), Failure> {
    let got = adapter.recall(scope_key).await.map_err(|error| Failure {
        step,
        message: format!("recall scope {scope}: {error:?}"),
    })?;
    for pair in got.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if !(a.updated > b.updated || (a.updated == b.updated && a.root_cause <= b.root_cause)) {
            return Err(Failure {
                step,
                message: format!(
                    "a recall is freshest first: {:?} ({}) came before {:?} ({})",
                    a.root_cause, a.updated, b.root_cause, b.updated
                ),
            });
        }
    }
    for problem in &got {
        check_problem(step, scope, model, problem)?;
    }
    let mut seen: Vec<ProblemObs> = got.iter().map(ProblemObs::of).collect();
    seen.sort_by(|a, b| a.root_cause.cmp(&b.root_cause));
    same(
        step,
        &format!("recall of scope {scope}"),
        &seen,
        &model.recall(scope),
    )
}

async fn run_case(make: &Make<'_>, plan: &Plan, seed: u64, ops: Vec<Op>) -> Result<(), Failure> {
    let tag = fresh(seed);
    let adapter = make(plan.clone()).await;
    let scopes: Vec<Scope> = (0..3).map(|n| scope_of(&tag, n)).collect();
    let mut model = Model::new(plan.settings.limits, scopes.len());
    for (step, op) in ops.iter().enumerate() {
        match op {
            Op::Record { scope, fault, .. } => {
                let s = usize::from(*scope);
                let (draft, rec) = build(&tag, op).expect("a record");
                let refusal = refusal_of(*fault, s < 2);
                let expected = model.record(s, refusal, &rec);
                let got = adapter.record(&scopes[s], draft).await;
                answer(step, &format!("{op:?}"), s, &mut model, got, expected)?;
            }
            Op::Observe {
                scope,
                cause,
                n,
                success,
                fault,
            } => {
                let s = usize::from(*scope);
                let id = id_of(&tag, *cause, *n);
                let (outcome, detail, refusal) = match fault {
                    ObsFault::None => (outcome_of(*success), "the build passed".to_owned(), None),
                    ObsFault::Secret => (
                        outcome_of(*success),
                        format!("the key is {SECRET}"),
                        Some("Redacted"),
                    ),
                    ObsFault::Address => (
                        outcome_of(*success),
                        ADDRESS.to_owned(),
                        (s < 2).then_some("NamesAddress"),
                    ),
                };
                let expected = model.observe(s, refusal, &id, (outcome, detail.clone()));
                let got = adapter
                    .observe(
                        &scopes[s],
                        &AttemptId::new(id),
                        Observation::new(outcome, detail),
                    )
                    .await;
                answer(step, &format!("{op:?}"), s, &mut model, got, expected)?;
            }
            Op::Recall { scope } => {
                let s = usize::from(*scope);
                recall_step(step, &adapter, &mut model, s, &scopes[s]).await?;
            }
            Op::Sweep { scope, cut } => {
                let s = usize::from(*scope);
                let times = model.recorded(s);
                let before = match cut {
                    Cut::Past => Timestamp::UNIX_EPOCH,
                    Cut::Future => Timestamp::from_second(4_102_444_800).expect("the year 2100"),
                    Cut::At(k) => times
                        .get(usize::from(*k) % times.len().max(1))
                        .copied()
                        .unwrap_or(Timestamp::UNIX_EPOCH),
                };
                let expected = model.sweep(s, before);
                let got = adapter
                    .sweep(&scopes[s], before)
                    .await
                    .map_err(|error| Failure {
                        step,
                        message: format!("{op:?}: {error:?}"),
                    })?;
                same(
                    step,
                    &format!("{op:?}: the attempts removed"),
                    &got,
                    &expected,
                )?;
            }
        }
    }
    let step = ops.len();
    for (s, scope) in scopes.iter().enumerate() {
        recall_step(step, &adapter, &mut model, s, scope).await?;
    }
    Ok(())
}

fn outcome_of(success: bool) -> Outcome {
    if success {
        Outcome::Success
    } else {
        Outcome::Failure
    }
}

/// Run the property: `ADAM_TEST_CASES` sequences against the adapter `make` builds, each compared with the
/// [`Model`] after every step and at the end.
///
/// `make(plan)` builds an adapter with the plan's bounds; it is called once per case, and every case names its scopes
/// afresh, so a case needs no cleanup.
///
/// # Panics
///
/// When the adapter and the model disagree, with the shrunk sequence, the seed and the replay line.
pub async fn run(make: &Make<'_>, test_name: &str) {
    let plan = plan();
    drive(
        "si_memory_properties",
        test_name,
        op_strategy(),
        |seed, ops| run_case(make, &plan, seed, ops),
    )
    .await;
}

/// Write the property of an L1 [`SiMemory`] adapter: `si_memory_agrees_with_the_model` (ADR 0095, T6).
///
/// `$make` is an `async fn(&Plan) -> DynSiMemory`, the one `si_memory_conformance!` takes; the adapter must be built
/// with the plan it is given (three problems per scope, three attempts per problem). The optional second path is a
/// `fn() -> bool` whose `false` skips the test.
#[macro_export]
macro_rules! si_memory_properties {
    ($make:path $(, $available:path)?) => {
        #[::tokio::test(flavor = "multi_thread")]
        async fn si_memory_agrees_with_the_model() {
            $(if !$available() { return; })?
            $crate::stronger::problems::run(
                &|plan: $crate::Plan| ::std::boxed::Box::pin(async move { $make(&plan).await }),
                "si_memory_agrees_with_the_model",
            )
            .await;
        }
    };
}

/// The settings a run was built with, for a double that needs them.
#[must_use]
pub fn settings() -> Settings {
    plan().settings
}
