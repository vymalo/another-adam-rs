//! The L2 [`Memory`] port against its reference model (ADR 0095, T6).
//!
//! The [`Model`] is the port's documented contract as a few plain functions: a lesson is keyed by the configured scope,
//! its audience and its (scrubbed) root cause; a record updates the lesson its key holds and keeps its creation time; an
//! audience **serves** at most `lessons_per_audience` lessons, and a record that would make it serve more is refused
//! with nothing written (a new key, or a retired one coming back, needs a free slot; an update of a served one does
//! not); `retire` keeps the lesson and stops serving it, and retiring a retired lesson changes nothing; `recall` answers
//! the audience's served lessons; two configured scopes never read each other's. A refused text is refused before
//! anything is read or written: the model asks the port's own [`prepare`] for that, the call every adapter makes.
//!
//! The adapter's clock is its own, so a time is not predicted: the runner checks the relations the contract gives
//! (`created` never moves, `updated` is not before `created`, `retired_at` is set exactly while retired, a recall is
//! freshest first) and compares everything else with the model.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;

use adam_core::Timestamp;
use adam_memory::{
    Audience, Lesson, LessonDraft, LessonLimits, LessonProvenance, LessonSettings, LessonState,
    Memory, MemoryScope, prepare,
};
use proptest::prelude::*;

use super::seeds::{Failure, drive, fresh, kind, same};
use crate::{DynMemory, LessonPlan, SECRET, TOKEN};

/// The audience bound the properties run with: small, so a sequence meets the limit, the refusal and the revival.
pub const AUDIENCE_LIMIT: usize = 3;

/// The plan the properties write with: the suite's scrubber and a bound of [`AUDIENCE_LIMIT`] lessons per audience.
///
/// The cause pool of a sequence holds eight keys, more than twice the bound, so a sequence can retire past it: every
/// adapter keeps every retired lesson, as the port says.
#[must_use]
pub fn plan() -> LessonPlan {
    let mut limits = LessonLimits::default();
    limits.lessons_per_audience = AUDIENCE_LIMIT;
    LessonPlan::with_limits(LessonPlan::default().settings.scrubber, limits)
}

/// A lesson without its times: what a model can predict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obs {
    audience: String,
    root_cause: String,
    remedy: String,
    rationale: String,
    anchors: Vec<String>,
    sources: Vec<String>,
    review: String,
    state: LessonState,
    retired: bool,
}

impl Obs {
    fn of(lesson: &Lesson) -> Self {
        Self {
            audience: lesson.audience.as_str().to_owned(),
            root_cause: lesson.root_cause.clone(),
            remedy: lesson.remedy.clone(),
            rationale: lesson.rationale.clone(),
            anchors: lesson.anchors.clone(),
            sources: lesson.provenance.sources.clone(),
            review: lesson.provenance.review.clone(),
            state: lesson.state,
            retired: lesson.retired_at.is_some(),
        }
    }
}

/// The reference model of [`Memory`]: every configured scope, every audience, every lesson.
#[derive(Debug)]
pub struct Model {
    settings: LessonSettings,
    scopes: Vec<MemoryScope>,
    state: BTreeMap<(usize, String), BTreeMap<String, Lesson>>,
}

impl Model {
    /// An empty model of adapters configured with `scopes` (named by index) and `settings`.
    #[must_use]
    pub fn new(settings: LessonSettings, scopes: Vec<MemoryScope>) -> Self {
        Self {
            settings,
            scopes,
            state: BTreeMap::new(),
        }
    }

    /// `record` on the adapter of scope `scope`.
    ///
    /// # Errors
    ///
    /// The variant name of the refusal the port gives.
    pub fn record(&mut self, scope: usize, draft: LessonDraft) -> Result<Lesson, String> {
        let prepared = prepare(
            &self.scopes[scope],
            draft,
            &self.settings,
            Timestamp::UNIX_EPOCH,
        )
        .map_err(|error| kind(&error))?;
        let limit = self.settings.limits.lessons_per_audience;
        let lessons = self
            .state
            .entry((scope, prepared.audience.as_str().to_owned()))
            .or_default();
        let served = lessons.values().filter(|l| l.state.is_served()).count();
        let already = lessons
            .get(&prepared.root_cause)
            .is_some_and(|l| l.state.is_served());
        if !already && served >= limit {
            return Err("AudienceFull".to_owned());
        }
        lessons.insert(prepared.root_cause.clone(), prepared.clone());
        Ok(prepared)
    }

    /// `recall` on the adapter of scope `scope`: the served lessons, in no particular order.
    ///
    /// # Errors
    ///
    /// `EmptyField` for a blank audience.
    pub fn recall(&self, scope: usize, audience: &Audience) -> Result<Vec<Lesson>, String> {
        audience.validate().map_err(|error| kind(&error))?;
        Ok(self
            .state
            .get(&(scope, audience.as_str().to_owned()))
            .map(|lessons| {
                lessons
                    .values()
                    .filter(|l| l.state.is_served())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    /// `retire` on the adapter of scope `scope`.
    ///
    /// # Errors
    ///
    /// `EmptyField` for a blank audience, `LessonNotFound` when the audience holds no lesson under `root_cause`.
    pub fn retire(
        &mut self,
        scope: usize,
        audience: &Audience,
        root_cause: &str,
    ) -> Result<Lesson, String> {
        audience.validate().map_err(|error| kind(&error))?;
        let lesson = self
            .state
            .get_mut(&(scope, audience.as_str().to_owned()))
            .and_then(|lessons| lessons.get_mut(root_cause))
            .ok_or_else(|| "LessonNotFound".to_owned())?;
        if lesson.state != LessonState::Retired {
            lesson.state = LessonState::Retired;
            lesson.retired_at = Some(Timestamp::UNIX_EPOCH);
        }
        Ok(lesson.clone())
    }

    /// The state of one lesson, whether it is served, retired, or absent.
    #[must_use]
    pub fn state_of(&self, scope: usize, audience: &str, root_cause: &str) -> Option<LessonState> {
        self.state
            .get(&(scope, audience.to_owned()))
            .and_then(|lessons| lessons.get(root_cause))
            .map(|l| l.state)
    }

    /// Every `(scope, audience)` the model has seen a write for.
    #[must_use]
    pub fn audiences(&self) -> Vec<(usize, String)> {
        self.state.keys().cloned().collect()
    }
}

/// What a draft gets wrong, if anything. Each refusal is a rule of [`prepare`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A valid draft.
    None,
    /// A remedy the scrub turns into the redaction marker: refused.
    SecretRemedy,
    /// A rationale that names a URL: refused whatever the audience.
    AddressRationale,
    /// A remedy over the byte bound.
    TooLongRemedy,
    /// A blank root cause.
    EmptyCause,
    /// A root cause that holds a secret.
    SecretCause,
    /// More anchors than the bound.
    TooManyAnchors,
    /// No source.
    NoSources,
    /// More sources than the bound.
    TooManySources,
    /// A blank review.
    EmptyReview,
    /// A blank audience.
    EmptyAudience,
}

/// One step of a sequence. Scopes, audiences and causes are indexes, so a shrunk sequence stays meaningful.
#[derive(Clone, Debug)]
pub enum Op {
    /// `record` a lesson of cause `cause` (a spelling of one of eight keys) to audience `aud` of scope `scope`.
    Record {
        /// Which configured scope's adapter (0 or 1).
        scope: u8,
        /// Which audience (0 or 1).
        aud: u8,
        /// Which spelling of the cause pool (0 to 8; 5 spells key 0 with a token the scrub removes).
        cause: u8,
        /// Which body of the lesson (0 to 3).
        body: u8,
        /// What the draft gets wrong.
        fault: Fault,
    },
    /// `recall` an audience.
    Recall {
        /// Which scope.
        scope: u8,
        /// Which audience.
        aud: u8,
    },
    /// `retire` a cause: 0 to 4 and 6 to 8 are the stored keys, 5 the unscrubbed spelling of key 0 (not found), 9 a cause never written.
    Retire {
        /// Which scope.
        scope: u8,
        /// Which audience.
        aud: u8,
        /// Which cause.
        cause: u8,
    },
    /// `recall` with a blank audience.
    RecallBlank,
    /// `retire` with a blank audience.
    RetireBlank,
}

fn fault() -> impl Strategy<Value = Fault> {
    prop_oneof![
        40 => Just(Fault::None),
        1 => Just(Fault::SecretRemedy),
        1 => Just(Fault::AddressRationale),
        1 => Just(Fault::TooLongRemedy),
        1 => Just(Fault::EmptyCause),
        1 => Just(Fault::SecretCause),
        1 => Just(Fault::TooManyAnchors),
        1 => Just(Fault::NoSources),
        1 => Just(Fault::TooManySources),
        1 => Just(Fault::EmptyReview),
        1 => Just(Fault::EmptyAudience),
    ]
}

/// The audience of a write or a retire: the first three times in four, so a sequence of twenty steps fills one audience
/// past twice its bound with retired lessons now and then (the cause pool is eight keys).
fn audience() -> impl Strategy<Value = u8> {
    prop_oneof![3 => Just(0u8), 1 => Just(1u8)]
}

/// The generator of one step.
pub fn op_strategy() -> BoxedStrategy<Op> {
    prop_oneof![
        12 => (0u8..2, audience(), 0u8..9, 0u8..4, fault())
            .prop_map(|(scope, aud, cause, body, fault)| Op::Record { scope, aud, cause, body, fault }),
        4 => (0u8..2, 0u8..2).prop_map(|(scope, aud)| Op::Recall { scope, aud }),
        5 => (0u8..2, audience(), 0u8..10).prop_map(|(scope, aud, cause)| Op::Retire { scope, aud, cause }),
        1 => Just(Op::RecallBlank),
        1 => Just(Op::RetireBlank),
    ]
    .boxed()
}

/// The eight keys of the pool (index 5 aside), then the spelling the scrub folds into the first.
fn cause_raw(index: u8) -> String {
    match index {
        0 => "cause 0".to_owned(),
        1 => "cause 1".to_owned(),
        2 => "cause 2".to_owned(),
        3 => "cause 3 ".to_owned(),
        4 => "cause é".to_owned(),
        6..=8 => format!("cause {index}"),
        _ => format!("cause {TOKEN}0"),
    }
}

/// What `retire` is given for a cause index.
fn retire_target(index: u8) -> String {
    match index {
        0..=8 => cause_raw(index),
        _ => "cause that was never written".to_owned(),
    }
}

fn draft_of(audience: &Audience, cause: u8, body: u8, fault: Fault) -> LessonDraft {
    let remedy = match body {
        0 => "restart the worker".to_owned(),
        1 => "regenerate the lockfile".to_owned(),
        2 => format!("drop the {TOKEN} for a retry"),
        _ => String::new(),
    };
    let mut draft = LessonDraft::new(
        audience.clone(),
        cause_raw(cause),
        LessonProvenance::new(["scope-a", "scope-b"], "the reviewer"),
    )
    .remedy(remedy)
    .rationale(format!("the lease had expired ({body})"));
    if body % 2 == 1 {
        draft = draft.anchors(["the manifest"]);
    }
    match fault {
        Fault::None => {}
        Fault::SecretRemedy => draft.remedy = format!("the key is {SECRET}"),
        Fault::AddressRationale => draft.rationale = "see https://example.com/page".to_owned(),
        Fault::TooLongRemedy => draft.remedy = "x".repeat(2048),
        Fault::EmptyCause => draft.root_cause = "  ".to_owned(),
        Fault::SecretCause => draft.root_cause = format!("cause {SECRET}"),
        Fault::TooManyAnchors => draft.anchors = (0..40).map(|n| format!("anchor {n}")).collect(),
        Fault::NoSources => draft.provenance.sources.clear(),
        Fault::TooManySources => {
            draft.provenance.sources = (0..40).map(|n| format!("source {n}")).collect();
        }
        Fault::EmptyReview => draft.provenance.review = " ".to_owned(),
        Fault::EmptyAudience => draft.audience = Audience::new(" "),
    }
    draft
}

/// Builds the adapter of one configured scope over the one store of the run.
pub type Make<'a> =
    dyn Fn(LessonPlan, MemoryScope) -> Pin<Box<dyn Future<Output = DynMemory>>> + 'a;

type Key = (usize, String, String);

/// What the runner remembers of the times an adapter chose.
#[derive(Default)]
struct Seen {
    created: HashMap<Key, Timestamp>,
    retired: HashMap<Key, Lesson>,
}

fn times(step: usize, seen: &mut Seen, key: &Key, lesson: &Lesson) -> Result<(), Failure> {
    let bad = |message: String| Err(Failure { step, message });
    if let Some(created) = seen.created.get(key) {
        if *created != lesson.created {
            return bad(format!(
                "{key:?}: `created` moved from {created} to {}",
                lesson.created
            ));
        }
    } else {
        seen.created.insert(key.clone(), lesson.created);
    }
    if lesson.updated < lesson.created {
        return bad(format!("{key:?}: `updated` is before `created`"));
    }
    if lesson.retired_at.is_some() != (lesson.state == LessonState::Retired) {
        return bad(format!(
            "{key:?}: `retired_at` {:?} does not match the state {:?}",
            lesson.retired_at, lesson.state
        ));
    }
    Ok(())
}

fn fresher_first(step: usize, lessons: &[Lesson]) -> Result<(), Failure> {
    for pair in lessons.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let ordered =
            a.updated > b.updated || (a.updated == b.updated && a.root_cause <= b.root_cause);
        if !ordered {
            return Err(Failure {
                step,
                message: format!(
                    "a recall is freshest first, then by root cause: {:?} ({}) came before {:?} ({})",
                    a.root_cause, a.updated, b.root_cause, b.updated
                ),
            });
        }
    }
    Ok(())
}

fn by_cause(mut lessons: Vec<Obs>) -> Vec<Obs> {
    lessons.sort_by(|a, b| a.root_cause.cmp(&b.root_cause));
    lessons
}

/// Compare one answer of a write: both Ok and equal, or both refused by the same variant.
fn answer(
    step: usize,
    what: &str,
    adapter: Result<Lesson, adam_memory::MemoryError>,
    model: Result<Lesson, String>,
) -> Result<Option<Lesson>, Failure> {
    match (adapter, model) {
        (Ok(a), Ok(m)) => same(step, what, &Obs::of(&a), &Obs::of(&m)).map(|()| Some(a)),
        (Err(a), Err(m)) => {
            same(step, &format!("{what}: the refusal"), &kind(&a), &m).map(|()| None)
        }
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

async fn run_case(
    make: &Make<'_>,
    plan: &LessonPlan,
    seed: u64,
    ops: Vec<Op>,
) -> Result<(), Failure> {
    let tag = fresh(seed);
    let scopes: Vec<MemoryScope> = (0..2)
        .map(|n| MemoryScope::new(format!("{tag}-s{n}")))
        .collect();
    let audiences: Vec<String> = (0..2).map(|n| format!("{tag}-aud{n}")).collect();
    let mut adapters: Vec<DynMemory> = Vec::new();
    for scope in &scopes {
        adapters.push(make(plan.clone(), scope.clone()).await);
    }
    let mut model = Model::new(plan.settings.clone(), scopes);
    let mut seen = Seen::default();
    for (step, op) in ops.iter().enumerate() {
        match op {
            Op::Record {
                scope,
                aud,
                cause,
                body,
                fault,
            } => {
                let s = usize::from(*scope);
                let audience = Audience::new(&audiences[usize::from(*aud)]);
                let draft = draft_of(&audience, *cause, *body, *fault);
                let expected = model.record(s, draft.clone());
                let got = adapters[s].record(draft).await;
                if let Some(lesson) = answer(step, &format!("record {op:?}"), got, expected)? {
                    let key = (
                        s,
                        lesson.audience.as_str().to_owned(),
                        lesson.root_cause.clone(),
                    );
                    times(step, &mut seen, &key, &lesson)?;
                    seen.retired.remove(&key);
                }
            }
            Op::Recall { scope, aud } => {
                let s = usize::from(*scope);
                let audience = Audience::new(&audiences[usize::from(*aud)]);
                recall_step(step, &adapters[s], &model, s, &audience, &mut seen).await?;
            }
            Op::Retire { scope, aud, cause } => {
                let s = usize::from(*scope);
                let audience = Audience::new(&audiences[usize::from(*aud)]);
                let target = retire_target(*cause);
                let before = model.state_of(s, audience.as_str(), &target);
                let expected = model.retire(s, &audience, &target);
                let got = adapters[s].retire(&audience, &target).await;
                if let Some(lesson) = answer(step, &format!("retire {op:?}"), got, expected)? {
                    let key = (s, audience.as_str().to_owned(), target.clone());
                    times(step, &mut seen, &key, &lesson)?;
                    if before == Some(LessonState::Retired)
                        && let Some(first) = seen.retired.get(&key)
                    {
                        same(
                            step,
                            "retiring a retired lesson answers the record as stored",
                            &lesson,
                            first,
                        )?;
                    }
                    seen.retired.insert(key, lesson);
                }
            }
            Op::RecallBlank => {
                let blank = Audience::new("  ");
                let got = adapters[0]
                    .recall(&blank)
                    .await
                    .map(|_| ())
                    .map_err(|e| kind(&e));
                let expected = model.recall(0, &blank).map(|_| ());
                same(step, "recall of a blank audience", &got, &expected)?;
            }
            Op::RetireBlank => {
                let blank = Audience::new("  ");
                let got = adapters[0]
                    .retire(&blank, "cause 0")
                    .await
                    .map(|l| Obs::of(&l))
                    .map_err(|e| kind(&e));
                let expected = model.retire(0, &blank, "cause 0").map(|l| Obs::of(&l));
                same(step, "retire with a blank audience", &got, &expected)?;
            }
        }
    }
    // The whole state: every audience written, and one never written.
    let step = ops.len();
    let mut every = model.audiences();
    every.push((0, format!("{tag}-never")));
    for (s, name) in every {
        recall_step(
            step,
            &adapters[s],
            &model,
            s,
            &Audience::new(name),
            &mut seen,
        )
        .await?;
    }
    Ok(())
}

async fn recall_step(
    step: usize,
    adapter: &DynMemory,
    model: &Model,
    scope: usize,
    audience: &Audience,
    seen: &mut Seen,
) -> Result<(), Failure> {
    let got = adapter.recall(audience).await.map_err(|error| Failure {
        step,
        message: format!("recall {audience}: {error:?}"),
    })?;
    let expected = model.recall(scope, audience).map_err(|m| Failure {
        step,
        message: format!("the model refused a recall: {m}"),
    })?;
    fresher_first(step, &got)?;
    for lesson in &got {
        let key = (
            scope,
            audience.as_str().to_owned(),
            lesson.root_cause.clone(),
        );
        times(step, seen, &key, lesson)?;
    }
    same(
        step,
        &format!("recall of {audience} (scope {scope})"),
        &by_cause(got.iter().map(Obs::of).collect()),
        &by_cause(expected.iter().map(Obs::of).collect()),
    )
}

/// Run the property: `ADAM_TEST_CASES` sequences against the adapters `make` builds, each compared with the
/// [`Model`] after every step and at the end.
///
/// `make(plan, scope)` builds the adapter of one configured scope over **one** store; the property builds two, so
/// two scopes share it. It is called twice per case: every case names its scopes and audiences afresh, so a case needs
/// no cleanup.
///
/// # Panics
///
/// When the adapter and the model disagree, with the shrunk sequence, the seed and the replay line.
pub async fn run(make: &Make<'_>, test_name: &str) {
    let plan = plan();
    drive(
        "memory_properties",
        test_name,
        op_strategy(),
        |seed, ops| run_case(make, &plan, seed, ops),
    )
    .await;
}

/// Write the property of an L2 [`Memory`] adapter: `memory_agrees_with_the_model` (ADR 0095, T6).
///
/// `$make` is an `async fn(&LessonPlan, &MemoryScope) -> DynMemory`, the one `memory_conformance!` takes; the adapter
/// must be built with the plan it is given (it carries the bound of three lessons per audience). The optional second
/// path is a `fn() -> bool` whose `false` skips the test (`ADAM_TEST_REQUIRE_DB=1` makes the hook fail instead).
#[macro_export]
macro_rules! memory_properties {
    ($make:path $(, $available:path)?) => {
        #[::tokio::test(flavor = "multi_thread")]
        async fn memory_agrees_with_the_model() {
            $(if !$available() { return; })?
            $crate::stronger::lessons::run(
                &|plan: $crate::LessonPlan, scope: $crate::MemoryScope| {
                    ::std::boxed::Box::pin(async move { $make(&plan, &scope).await })
                },
                "memory_agrees_with_the_model",
            )
            .await;
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_refuses_a_new_lesson_in_a_full_audience_and_serves_a_retired_one_again_when_a_slot_is_free()
     {
        let plan = plan();
        let mut model = Model::new(plan.settings.clone(), vec![MemoryScope::new("s")]);
        let audience = Audience::new("a");
        for n in 0..AUDIENCE_LIMIT {
            model
                .record(
                    0,
                    draft_of(&audience, u8::try_from(n).unwrap(), 0, Fault::None),
                )
                .unwrap();
        }
        assert_eq!(
            model
                .record(0, draft_of(&audience, 4, 0, Fault::None))
                .unwrap_err(),
            "AudienceFull"
        );
        // An update of a served lesson needs no slot.
        model
            .record(0, draft_of(&audience, 0, 1, Fault::None))
            .unwrap();
        model.retire(0, &audience, "cause 0").unwrap();
        model
            .record(0, draft_of(&audience, 4, 0, Fault::None))
            .unwrap();
        // The retired one is full again: its revival needs the slot the new one took.
        assert_eq!(
            model
                .record(0, draft_of(&audience, 0, 0, Fault::None))
                .unwrap_err(),
            "AudienceFull"
        );
    }
}
