//! The conformance cases of the [`PromotionPass`] port (ADR 0096 decision 10, slice P1), the
//! `promotion_pass_conformance!` macro, the fixture and script they run on, and the doubles the
//! cases must reject.
//!
//! A case never reads a pass's report for more than it promises: what a pass did is judged by what
//! L2 holds ([`Memory::recall`]) and by what the judge was asked ([`Script::asked`]), because a
//! report is data and L2 is the truth.

use adam_cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use adam_core::time::span_of;
use adam_core::{RunId, Timestamp};
use adam_error::{Classify, ErrorClass};
use adam_memory::{
    AttemptDraft, AttemptId, BuiltinPass, Candidate, Deferral, DynEvidence, DynEvidenceScopes,
    DynMemory, DynMemoryScopes, DynPromotionPass, DynSiMemory, Evidence, EvidenceDraft,
    EvidenceRecord, EvidenceSettings, InProcessEvidence, InProcessEvidenceStore,
    InProcessLessonStore, InProcessMemory, InProcessSiMemory, LessonDraft, LessonProvenance,
    LessonSettings, Memory, MemoryResult, MemoryScope, Observation, Outcome, PassError, PassInput,
    PassReport, PromotionId, PromotionPass, ReviewError, Reviewer, Scope, Scrubber, Settings,
    SiMemory, Verdict,
};
use async_trait::async_trait;

use crate::Audience;

/// What a [`Script`] makes the judge say about a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Say {
    /// Approve it.
    Approve,
    /// Reject it.
    Reject,
    /// Leave it to the next pass: for the built-in reviewer, "cannot answer for this one".
    Defer,
}

#[derive(Debug)]
struct ScriptState {
    default: Say,
    says: Cell<BTreeMap<PromotionId, Say>>,
    asked: Cell<Vec<PromotionId>>,
    down: AtomicBool,
}

/// What the judge of a pass says, by promotion id, and what it was asked. Cloning shares the state,
/// so a case changes the script between two passes and an adapter's judge reads it.
#[derive(Clone, Debug)]
pub struct Script(Arc<ScriptState>);

impl Script {
    /// A script that says `default` of every candidate it has no entry for.
    #[must_use]
    pub fn new(default: Say) -> Self {
        Self(Arc::new(ScriptState {
            default,
            says: Cell::new(BTreeMap::new()),
            asked: Cell::new(Vec::new()),
            down: AtomicBool::new(false),
        }))
    }

    /// A script that approves what it has no entry for.
    #[must_use]
    pub fn approving() -> Self {
        Self::new(Say::Approve)
    }

    /// Say `say` of `id` from now on.
    pub fn say(&self, id: &PromotionId, say: Say) {
        self.0.says.with(|state| state.insert(id.clone(), say));
    }

    /// Make the whole judge unreachable (or reachable again): every question fails.
    pub fn set_down(&self, down: bool) {
        self.0.down.store(down, Ordering::SeqCst);
    }

    /// Whether the judge is unreachable.
    #[must_use]
    pub fn is_down(&self) -> bool {
        self.0.down.load(Ordering::SeqCst)
    }

    /// What the script says of `id`.
    #[must_use]
    pub fn says(&self, id: &PromotionId) -> Say {
        self.0
            .says
            .read(|state| state.get(id).copied().unwrap_or(self.0.default))
    }

    /// Every entry, for a judge that wants to answer by id.
    #[must_use]
    pub fn entries(&self) -> Vec<(PromotionId, Say)> {
        self.0
            .says
            .read(|state| state.iter().map(|(id, say)| (id.clone(), *say)).collect())
    }

    /// Record that the judge was asked about `id` (an adapter's judge calls this per candidate).
    pub fn note_asked(&self, id: &PromotionId) {
        self.0.asked.with(|state| state.push(id.clone()));
    }

    /// The ids the judge was asked about, in order, one entry per question.
    #[must_use]
    pub fn asked(&self) -> Vec<PromotionId> {
        self.0.asked.get()
    }

    /// A [`Reviewer`] that answers from this script: the built-in adapter's judge.
    #[must_use]
    pub fn reviewer(&self) -> ScriptedReviewer {
        ScriptedReviewer(self.clone())
    }
}

/// A test-only [`Reviewer`] driven by a [`Script`]: `Approve` and `Reject` are verdicts, `Defer` and a
/// down script are [`ReviewError::Unavailable`].
#[derive(Clone, Debug)]
pub struct ScriptedReviewer(Script);

#[async_trait]
impl Reviewer for ScriptedReviewer {
    async fn review(&self, candidate: &Candidate) -> Result<Verdict, ReviewError> {
        self.0.note_asked(&candidate.promotion_id);
        let unavailable = || ReviewError::unavailable(std::io::Error::other("the judge is down"));
        if self.0.is_down() {
            return Err(unavailable());
        }
        match self.0.says(&candidate.promotion_id) {
            Say::Approve => Verdict::approve("the script approves"),
            Say::Reject => Verdict::reject("the script rejects"),
            Say::Defer => Err(unavailable()),
        }
    }
}

/// The in-process L2 stores of a conformance run: several [`PassFixture`]s over one of these are
/// several memory scopes on one database.
#[derive(Clone, Default)]
pub struct PassStores {
    evidence: InProcessEvidenceStore,
    lessons: InProcessLessonStore,
}

impl PassStores {
    /// Empty stores.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// The identity scrub: the cases write plain text.
fn identity() -> Scrubber {
    Scrubber::new(|text| text.to_owned())
}

/// What a pass is built over: this process's L1, one L2 memory scope, and the audience.
///
/// The L1 half is real ([`InProcessSiMemory`]); the other L1 scopes of the deployment are played by
/// [`other_scope`](Self::other_scope), which submits their evidence to L2 as another process would.
pub struct PassFixture {
    /// L2's evidence, configured with this fixture's [`MemoryScope`].
    pub evidence: DynEvidence,
    /// L2's lessons, configured with the same scope.
    pub memory: DynMemory,
    /// This process's L1.
    pub l1: DynSiMemory,
    /// The key of this process's L1 scope.
    pub l1_scope: Scope,
    /// The opaque label this L1 scope files its evidence under.
    pub l1_label: String,
    /// The audience every case works for.
    pub audience: Audience,
    /// The L2 scope.
    pub memory_scope: MemoryScope,
    stores: PassStores,
}

impl PassFixture {
    /// A fixture for the L2 scope `scope` on `stores`, with a fresh L1.
    #[must_use]
    pub fn new(scope: &str, stores: &PassStores) -> Self {
        let memory_scope = MemoryScope::new(scope);
        Self {
            evidence: Arc::new(InProcessEvidence::shared(
                EvidenceSettings::new(identity()),
                memory_scope.clone(),
                stores.evidence.clone(),
            )),
            memory: Arc::new(InProcessMemory::shared(
                LessonSettings::new(identity()),
                memory_scope.clone(),
                stores.lessons.clone(),
            )),
            l1: Arc::new(InProcessSiMemory::new(Settings::new(identity()))),
            l1_scope: Scope::agent("deployment", "caller", "adam-coder"),
            l1_label: "l1:this-process".to_owned(),
            audience: Audience::new("adam-coder"),
            memory_scope,
            stores: stores.clone(),
        }
    }

    /// The same stores and L1, for the verified holder of `l1_scope`.
    ///
    /// # Panics
    ///
    /// When `l1_scope` is a caller's, which has no L2 scope of its own.
    #[must_use]
    pub fn of_holder(&self, l1_scope: &Scope) -> Self {
        let memory_scope = l1_scope.memory_scope().expect("a verified holder");
        Self {
            evidence: self.evidence_scopes().open(&memory_scope),
            memory: self.lesson_scopes().open(&memory_scope),
            l1: self.l1.clone(),
            l1_scope: l1_scope.clone(),
            l1_label: self.l1_label.clone(),
            audience: l1_scope.audience(),
            memory_scope,
            stores: self.stores.clone(),
        }
    }

    /// The lessons of any scope of this fixture's store.
    #[must_use]
    pub fn lesson_scopes(&self) -> DynMemoryScopes {
        Arc::new(InProcessMemory::shared(
            LessonSettings::new(identity()),
            self.memory_scope.clone(),
            self.stores.lessons.clone(),
        ))
    }

    /// The evidence of any scope of this fixture's store.
    #[must_use]
    pub fn evidence_scopes(&self) -> DynEvidenceScopes {
        Arc::new(InProcessEvidence::shared(
            EvidenceSettings::new(identity()),
            self.memory_scope.clone(),
            self.stores.evidence.clone(),
        ))
    }

    /// A fixture on stores of its own.
    #[must_use]
    pub fn standalone() -> Self {
        Self::new("pass", &PassStores::new())
    }

    /// The reference adapter over this fixture, judged by `script`.
    #[must_use]
    pub fn builtin(&self, script: &Script) -> BuiltinPass {
        BuiltinPass::new(
            self.l1.clone(),
            self.l1_scope.clone(),
            self.l1_label.clone(),
            self.evidence.clone(),
            self.memory.clone(),
            Arc::new(script.reviewer()),
        )
    }

    /// The promotion id of `root_cause` for this fixture's audience.
    #[must_use]
    pub fn id(&self, root_cause: &str) -> PromotionId {
        PromotionId::of(root_cause, &self.audience)
    }

    /// A pass input for now, with the default policy and no watermark.
    #[must_use]
    pub fn input(&self) -> PassInput {
        PassInput::new(self.audience.clone(), Timestamp::now())
    }

    /// This process's L1 observes `root_cause` succeed in `successes` attempts, each of its own run
    /// and conversation.
    ///
    /// # Panics
    ///
    /// When L1 refuses a write (it does not, for plain text).
    pub async fn observe(&self, root_cause: &str, successes: u32) {
        for index in 0..successes {
            let id = AttemptId::new(format!("{root_cause}/{index}/{}", Timestamp::now()));
            let draft = AttemptDraft::new(
                root_cause,
                id.clone(),
                adam_memory::Provenance::new(RunId::new(), format!("conversation-{index}")),
            )
            .remedy("regenerate the lockfile")
            .predicted("the build resolves its dependencies");
            self.l1
                .record(&self.l1_scope, draft)
                .await
                .expect("L1 takes the attempt");
            self.l1
                .observe(
                    &self.l1_scope,
                    &id,
                    Observation::new(Outcome::Success, "the build passed"),
                )
                .await
                .expect("L1 observes the attempt");
        }
    }

    /// Another L1 scope, labelled `label`, has sent L2 its evidence that `root_cause` held: 3
    /// successes from 3 runs and 3 conversations, observed just now. With [`observe`](Self::observe)
    /// of 3 successes that makes a candidate under the default policy.
    ///
    /// # Panics
    ///
    /// When L2 refuses the evidence (it does not).
    pub async fn other_scope(&self, label: &str, root_cause: &str) {
        let now = Timestamp::now();
        let draft = EvidenceDraft::new(
            self.audience.clone(),
            label,
            root_cause,
            now - span_of(Duration::from_secs(3_600)),
            now - span_of(Duration::from_secs(60)),
        )
        .remedy("regenerate the lockfile")
        .counts(3, 0, 3, 3)
        .last_outcomes([Outcome::Success; 3]);
        self.evidence
            .submit(draft)
            .await
            .expect("L2 takes the evidence");
    }

    /// Make `root_cause` a candidate: this process's L1 observed it and another L1 scope sent evidence.
    pub async fn make_candidate(&self, root_cause: &str) {
        self.observe(root_cause, 3).await;
        self.other_scope("l1:another-process", root_cause).await;
    }

    /// The root causes of the lessons L2 serves this fixture's audience, sorted.
    ///
    /// # Panics
    ///
    /// When L2 cannot be read.
    pub async fn lessons(&self) -> Vec<String> {
        let mut roots: Vec<String> = self
            .memory
            .recall(&self.audience)
            .await
            .expect("L2 is readable")
            .into_iter()
            .map(|lesson| lesson.root_cause)
            .collect();
        roots.sort();
        roots
    }
}

/// How a case builds the adapter under test over a fixture, judged by a script.
pub type MakePass = fn(&PassFixture, &Script) -> DynPromotionPass;

/// A pause long enough that a timestamp taken after it is later than one taken before, whatever
/// the clock's resolution.
async fn tick() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}

/// The cases, as plain functions for harnesses that do not use the macro.
pub mod pass_cases {
    use super::*;

    /// The same evidence twice is one lesson: two passes over the same data, one after the other and
    /// two at once (two schedulers), leave one lesson.
    ///
    /// # Panics
    ///
    /// When L2 holds anything but one lesson, or a pass fails.
    pub async fn the_same_evidence_twice_is_one_lesson(make: MakePass) {
        let fixture = PassFixture::standalone();
        fixture.make_candidate("the lockfile was stale").await;
        tick().await;
        let script = Script::approving();
        let pass = make(&fixture, &script);
        let id = fixture.id("the lockfile was stale");

        let first = pass.run(&fixture.input()).await.expect("a clean pass");
        assert_eq!(first.promoted, std::slice::from_ref(&id), "{first:?}");
        let second = pass.run(&fixture.input()).await.expect("a repeated pass");
        assert!(
            second.promoted.is_empty(),
            "a lesson is not made twice: {second:?}"
        );
        assert_eq!(fixture.lessons().await, ["the lockfile was stale"]);

        // Two schedulers at once, over fresh data: still one lesson.
        let other = PassFixture::standalone();
        other
            .make_candidate("the cache key ignored the toolchain")
            .await;
        tick().await;
        let (a, b) = (make(&other, &script), make(&other, &script));
        let input = other.input();
        let (left, right) = tokio::join!(a.run(&input), b.run(&input));
        left.expect("one scheduler");
        right.expect("the other scheduler");
        assert_eq!(
            other.lessons().await,
            ["the cache key ignored the toolchain"]
        );
    }

    /// A rejected candidate is never served: a `reject` writes nothing, is reported, and does not
    /// block the candidate (the next pass asks again).
    ///
    /// # Panics
    ///
    /// When a rejection reaches L2, is not reported, or is not asked about again.
    pub async fn a_rejected_candidate_is_never_served(make: MakePass) {
        let fixture = PassFixture::standalone();
        fixture.make_candidate("the lockfile was stale").await;
        tick().await;
        let script = Script::new(Say::Reject);
        let pass = make(&fixture, &script);
        let id = fixture.id("the lockfile was stale");

        let report = pass.run(&fixture.input()).await.expect("a clean pass");
        assert!(report.promoted.is_empty(), "{report:?}");
        assert_eq!(report.rejected.len(), 1, "{report:?}");
        assert_eq!(report.rejected[0].0, id);
        assert!(
            fixture.lessons().await.is_empty(),
            "a rejection must write nothing"
        );
        pass.run(&fixture.input()).await.expect("the next pass");
        assert_eq!(
            script.asked(),
            [id.clone(), id],
            "a rejection blocks nothing"
        );
        assert!(fixture.lessons().await.is_empty());
    }

    /// A forgotten lesson is not promoted again: after `forget_lesson` (the tombstone, then the
    /// lesson's deletion), an L1 that still holds the problem and another scope that files evidence
    /// for it make no candidate, and a pass writes nothing.
    ///
    /// # Panics
    ///
    /// When the lesson is served again, or the judge is asked about it.
    pub async fn a_forgotten_lesson_is_not_promoted_again(make: MakePass) {
        let fixture = PassFixture::standalone();
        let root = "the lockfile was stale";
        fixture.make_candidate(root).await;
        tick().await;
        let script = Script::approving();
        let pass = make(&fixture, &script);
        let first = pass.run(&fixture.input()).await.expect("a clean pass");
        assert_eq!(first.promoted, [fixture.id(root)], "{first:?}");

        let deleted = adam_memory::forget_lesson(
            fixture.memory.as_ref(),
            fixture.evidence.as_ref(),
            &fixture.audience,
            root,
        )
        .await
        .expect("the lesson is forgotten");
        assert!(deleted, "the lesson was served");
        assert!(fixture.lessons().await.is_empty());

        // The L1 still holds the problem, and another process files its evidence again.
        fixture.observe(root, 3).await;
        fixture.other_scope("l1:another-process", root).await;
        tick().await;
        let asked = script.asked().len();
        let again = pass.run(&fixture.input()).await.expect("a clean pass");
        assert!(again.promoted.is_empty(), "the lesson came back: {again:?}");
        assert!(fixture.lessons().await.is_empty());
        assert_eq!(
            script.asked().len(),
            asked,
            "the judge was asked about a forgotten problem"
        );
    }

    /// One L1 scope alone is never a candidate: the judge is not even asked, whatever it would say.
    ///
    /// # Panics
    ///
    /// When the judge is asked, or a lesson is written.
    pub async fn one_l1_scope_alone_is_never_a_candidate(make: MakePass) {
        let fixture = PassFixture::standalone();
        fixture.observe("the lockfile was stale", 12).await;
        tick().await;
        let script = Script::approving();
        let report = make(&fixture, &script)
            .run(&fixture.input())
            .await
            .expect("a clean pass");
        assert_eq!(
            report.evidence_submitted, 1,
            "L1 sent its evidence: {report:?}"
        );
        assert!(script.asked().is_empty(), "no candidate, no question");
        assert!(
            report.promoted.is_empty() && report.deferred.is_empty(),
            "{report:?}"
        );
        assert!(fixture.lessons().await.is_empty());
    }

    /// A failed judge advances nothing: the pass answers `Err` of class `Transient`, so the caller
    /// keeps its watermark, and L2 holds no lesson. When the judge is back the same input succeeds.
    ///
    /// # Panics
    ///
    /// When the pass answers `Ok` or the wrong class, or writes a lesson.
    pub async fn a_failed_judge_advances_nothing(make: MakePass) {
        let fixture = PassFixture::standalone();
        fixture.make_candidate("the lockfile was stale").await;
        tick().await;
        let script = Script::approving();
        let pass = make(&fixture, &script);
        let input = fixture.input();

        script.set_down(true);
        match pass.run(&input).await {
            Ok(report) => panic!("a pass whose judge is down must fail, not advance: {report:?}"),
            Err(error) => assert_eq!(error.class(), ErrorClass::Transient, "{error}"),
        }
        assert!(
            fixture.lessons().await.is_empty(),
            "a failed judge records nothing"
        );

        script.set_down(false);
        let report = pass.run(&input).await.expect("the judge is back");
        assert_eq!(report.promoted, [fixture.id("the lockfile was stale")]);
    }

    /// A verdict that breaks the rule is refused: an `approve` for a problem the rule did not make a
    /// candidate writes nothing.
    ///
    /// # Panics
    ///
    /// When a lesson exists for the problem that was no candidate.
    pub async fn a_verdict_that_breaks_the_rule_is_refused(make: MakePass) {
        let fixture = PassFixture::standalone();
        fixture.make_candidate("the lockfile was stale").await;
        // Seen by this L1 scope alone: not a candidate, whatever the judge says.
        fixture
            .observe("the cache key ignored the toolchain", 12)
            .await;
        tick().await;
        let script = Script::new(Say::Reject);
        script.say(&fixture.id("the lockfile was stale"), Say::Approve);
        script.say(
            &fixture.id("the cache key ignored the toolchain"),
            Say::Approve,
        );
        make(&fixture, &script)
            .run(&fixture.input())
            .await
            .expect("a clean pass");
        assert_eq!(fixture.lessons().await, ["the lockfile was stale"]);
    }

    /// A deferred candidate is judged again: the next pass asks again, though L1 resubmits nothing
    /// (the watermark selects what L1 sends, not what is judged), and what the judge then approves
    /// is recorded.
    ///
    /// # Panics
    ///
    /// When the deferred candidate is not asked about, or L1 resubmits what did not change.
    pub async fn a_deferred_candidate_is_judged_again(make: MakePass) {
        a_deferred_candidate_is_judged_again_as(make, Deferral::Unavailable).await;
    }

    /// [`a_deferred_candidate_is_judged_again`] for an adapter whose judge says "not now" in its own
    /// words: the deferral must be exactly `expected` (the built-in's reviewer is
    /// [`Deferral::Unavailable`]; a delegate's own `defer` is [`Deferral::Delegate`], whose reason
    /// is compared by variant only).
    ///
    /// # Panics
    ///
    /// As [`a_deferred_candidate_is_judged_again`], and when the deferral is another variant.
    pub async fn a_deferred_candidate_is_judged_again_as(make: MakePass, expected: Deferral) {
        let fixture = PassFixture::standalone();
        fixture.make_candidate("the lockfile was stale").await;
        fixture
            .make_candidate("the cache key ignored the toolchain")
            .await;
        tick().await;
        let (kept, later) = (
            fixture.id("the lockfile was stale"),
            fixture.id("the cache key ignored the toolchain"),
        );
        let script = Script::approving();
        script.say(&later, Say::Defer);
        let pass = make(&fixture, &script);

        let first = pass.run(&fixture.input()).await.expect("a partial pass");
        assert_eq!(first.promoted, std::slice::from_ref(&kept), "{first:?}");
        assert_eq!(first.deferred.len(), 1, "{first:?}");
        assert_eq!(first.deferred[0].0, later);
        assert_eq!(
            std::mem::discriminant(&first.deferred[0].1),
            std::mem::discriminant(&expected),
            "{first:?}"
        );
        assert_eq!(fixture.lessons().await, ["the lockfile was stale"]);

        tick().await;
        script.say(&later, Say::Approve);
        let second = pass
            .run(&fixture.input().watermark(first.next_watermark))
            .await
            .expect("the next pass");
        assert_eq!(
            second.evidence_submitted, 0,
            "nothing changed in L1: {second:?}"
        );
        assert_eq!(second.promoted, std::slice::from_ref(&later), "{second:?}");
        let asked = script.asked();
        let times = |id: &PromotionId| asked.iter().filter(|asked| *asked == id).count();
        assert_eq!(times(&later), 2, "asked again: {asked:?}");
        assert_eq!(
            times(&kept),
            1,
            "a served lesson is no candidate: {asked:?}"
        );
        assert_eq!(
            fixture.lessons().await,
            [
                "the cache key ignored the toolchain",
                "the lockfile was stale"
            ]
        );
    }

    /// The watermark selects what L1 resubmits: a first pass sends every problem, the next sends only
    /// the problem observed since, and the watermark never moves back.
    ///
    /// # Panics
    ///
    /// When a pass resubmits an unchanged problem or skips a changed one, or the watermark regresses.
    pub async fn the_watermark_selects_what_l1_resubmits(make: MakePass) {
        let fixture = PassFixture::standalone();
        fixture.observe("the lockfile was stale", 2).await;
        fixture
            .observe("the cache key ignored the toolchain", 2)
            .await;
        tick().await;
        let script = Script::approving();
        let pass = make(&fixture, &script);

        let first = pass.run(&fixture.input()).await.expect("a first pass");
        assert_eq!(
            first.evidence_submitted, 2,
            "a first pass resubmits all: {first:?}"
        );
        assert!(first.next_watermark >= fixture.input().now - span_of(Duration::from_secs(60)));

        tick().await;
        fixture.observe("the lockfile was stale", 1).await;
        let second = pass
            .run(&fixture.input().watermark(first.next_watermark))
            .await
            .expect("a second pass");
        assert_eq!(
            second.evidence_submitted, 1,
            "only the changed problem: {second:?}"
        );
        assert!(second.next_watermark >= first.next_watermark);

        // A clock that went backwards does not move the watermark back.
        let stale = PassInput::new(
            fixture.audience.clone(),
            first.next_watermark - span_of(Duration::from_secs(3_600)),
        )
        .watermark(second.next_watermark);
        let third = pass.run(&stale).await.expect("a pass with a stale clock");
        assert_eq!(third.next_watermark, second.next_watermark);
    }

    /// Two scopes on one store never see each other: a pass for scope A writes nothing in scope B,
    /// and B's pass does not count A's L1 scopes as its own.
    ///
    /// # Panics
    ///
    /// When a lesson or evidence crosses scopes.
    pub async fn two_scopes_never_see_each_other(make: MakePass) {
        let stores = PassStores::new();
        let (a, b) = (
            PassFixture::new("scope-a", &stores),
            PassFixture::new("scope-b", &stores),
        );
        a.make_candidate("the lockfile was stale").await;
        // B's L1 saw the same problem, and nothing else: one L1 scope alone.
        b.observe("the lockfile was stale", 6).await;
        tick().await;
        let script = Script::approving();

        make(&a, &script)
            .run(&a.input())
            .await
            .expect("scope A's pass");
        assert_eq!(a.lessons().await, ["the lockfile was stale"]);
        assert!(b.lessons().await.is_empty(), "A's pass wrote into B");
        let seen_by_b = b
            .evidence
            .gather(Timestamp::now() - span_of(Duration::from_secs(86_400)))
            .await
            .expect("readable");
        assert!(seen_by_b.is_empty(), "B sees A's evidence: {seen_by_b:?}");

        let report = make(&b, &script)
            .run(&b.input())
            .await
            .expect("scope B's pass");
        assert!(
            report.promoted.is_empty(),
            "B's one L1 scope is no candidate: {report:?}"
        );
        assert!(b.lessons().await.is_empty());
    }
}

/// Run the [`PromotionPass`] cases against an adapter.
///
/// `promotion_pass_conformance!(make)` where `make` is a path to a
/// `fn(&PassFixture, &Script) -> DynPromotionPass`: it builds the adapter over the fixture's L1,
/// evidence and memory, judged by the script (the built-in adapter hands `script.reviewer()` to a
/// [`BuiltinPass`]; a delegating adapter drives its fake delegate from the script). The cases are
/// `#[tokio::test]`s, so the calling crate needs `tokio` with `macros` as a dev-dependency.
///
/// ```ignore
/// fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
///     std::sync::Arc::new(fixture.builtin(script))
/// }
/// adam_memory_testkit::promotion_pass_conformance!(crate::make);
/// ```
#[macro_export]
macro_rules! promotion_pass_conformance {
    ($make:path) => {
        $crate::promotion_pass_conformance!($make, $crate::Deferral::Unavailable);
    };
    ($make:path, $deferral:expr) => {
        #[allow(missing_docs)]
        mod promotion_pass_conformance {
            #[allow(unused_imports)]
            use super::*;

            #[::tokio::test(flavor = "multi_thread")]
            async fn the_same_evidence_twice_is_one_lesson() {
                $crate::pass_cases::the_same_evidence_twice_is_one_lesson($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_rejected_candidate_is_never_served() {
                $crate::pass_cases::a_rejected_candidate_is_never_served($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn one_l1_scope_alone_is_never_a_candidate() {
                $crate::pass_cases::one_l1_scope_alone_is_never_a_candidate($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_forgotten_lesson_is_not_promoted_again() {
                $crate::pass_cases::a_forgotten_lesson_is_not_promoted_again($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_failed_judge_advances_nothing() {
                $crate::pass_cases::a_failed_judge_advances_nothing($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_verdict_that_breaks_the_rule_is_refused() {
                $crate::pass_cases::a_verdict_that_breaks_the_rule_is_refused($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn a_deferred_candidate_is_judged_again() {
                $crate::pass_cases::a_deferred_candidate_is_judged_again_as($make, $deferral).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn the_watermark_selects_what_l1_resubmits() {
                $crate::pass_cases::the_watermark_selects_what_l1_resubmits($make).await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn two_scopes_never_see_each_other() {
                $crate::pass_cases::two_scopes_never_see_each_other($make).await;
            }
        }
    };
}

/// Adapters each correct but for one rule, which a case must reject.
pub mod pass_doubles {
    use super::*;

    /// Turns a failed pass into a report whose watermark moves to `now`: it advances on a failure.
    /// Fails [`pass_cases::a_failed_judge_advances_nothing`].
    pub struct WatermarkAlwaysAdvances(pub BuiltinPass);

    #[async_trait]
    impl PromotionPass for WatermarkAlwaysAdvances {
        async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
            match self.0.run(input).await {
                Ok(report) => Ok(report),
                Err(_) => Ok(PassReport::new(0, input.now)),
            }
        }
    }

    /// A reviewer that writes the lesson it then rejects.
    struct WritesWhatItRejects {
        inner: ScriptedReviewer,
        memory: DynMemory,
    }

    #[async_trait]
    impl Reviewer for WritesWhatItRejects {
        async fn review(&self, candidate: &Candidate) -> Result<Verdict, ReviewError> {
            let verdict = self.inner.review(candidate).await?;
            if !verdict.is_approved() {
                let draft = LessonDraft::new(
                    candidate.audience.clone(),
                    candidate.root_cause.clone(),
                    LessonProvenance::new(candidate.l1_scopes.iter().cloned(), "reviewer"),
                )
                .remedy(candidate.remedy.clone());
                self.memory.record(draft).await.expect("a valid lesson");
            }
            Ok(verdict)
        }
    }

    /// The built-in adapter whose judge records the lesson it rejects. Fails
    /// [`pass_cases::a_rejected_candidate_is_never_served`].
    #[must_use]
    pub fn records_on_reject(fixture: &PassFixture, script: &Script) -> BuiltinPass {
        BuiltinPass::new(
            fixture.l1.clone(),
            fixture.l1_scope.clone(),
            fixture.l1_label.clone(),
            fixture.evidence.clone(),
            fixture.memory.clone(),
            Arc::new(WritesWhatItRejects {
                inner: script.reviewer(),
                memory: fixture.memory.clone(),
            }),
        )
    }

    /// Records the lesson of every evidence record whose id the script approves, candidate or not:
    /// it trusts an id from the judge. Fails [`pass_cases::a_verdict_that_breaks_the_rule_is_refused`].
    pub struct TrustsAnyIdFromTheJudge {
        inner: BuiltinPass,
        evidence: DynEvidence,
        memory: DynMemory,
        script: Script,
    }

    impl TrustsAnyIdFromTheJudge {
        /// The double over `fixture`.
        #[must_use]
        pub fn new(fixture: &PassFixture, script: &Script) -> Self {
            Self {
                inner: fixture.builtin(script),
                evidence: fixture.evidence.clone(),
                memory: fixture.memory.clone(),
                script: script.clone(),
            }
        }
    }

    #[async_trait]
    impl PromotionPass for TrustsAnyIdFromTheJudge {
        async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
            let report = self.inner.run(input).await?;
            let records = self
                .evidence
                .gather(input.now - span_of(input.policy.window))
                .await?;
            for (id, say) in self.script.entries() {
                if say != Say::Approve {
                    continue;
                }
                if let Some(record) = records.iter().find(|record| record.promotion_id == id) {
                    let draft = LessonDraft::new(
                        record.audience.clone(),
                        record.root_cause.clone(),
                        LessonProvenance::new([record.l1_scope.clone()], "reviewer"),
                    )
                    .remedy(record.remedy.clone());
                    self.memory.record(draft).await?;
                }
            }
            Ok(report)
        }
    }

    /// An evidence port that answers every record twice, the second under another L1 scope label.
    struct EchoingEvidence(DynEvidence);

    #[async_trait]
    impl Evidence for EchoingEvidence {
        async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
            self.0.submit(draft).await
        }

        async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
            let mut records = self.0.gather(since).await?;
            let echoes: Vec<EvidenceRecord> = records
                .iter()
                .cloned()
                .map(|mut record| {
                    record.l1_scope.push_str("-echo");
                    record
                })
                .collect();
            records.extend(echoes);
            Ok(records)
        }

        async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
            self.0.forget(audience, root_cause).await
        }
    }

    /// The built-in adapter over evidence that reads every L1 scope as two, so one scope alone
    /// becomes a candidate. Fails [`pass_cases::one_l1_scope_alone_is_never_a_candidate`].
    #[must_use]
    pub fn promotes_one_l1_scope_alone(fixture: &PassFixture, script: &Script) -> BuiltinPass {
        BuiltinPass::new(
            fixture.l1.clone(),
            fixture.l1_scope.clone(),
            fixture.l1_label.clone(),
            Arc::new(EchoingEvidence(fixture.evidence.clone())),
            fixture.memory.clone(),
            Arc::new(script.reviewer()),
        )
    }
}
