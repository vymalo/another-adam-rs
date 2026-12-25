//! The doubles the conformance suite must reject.
//!
//! Each one is correct but for one rule, so a case that fails against it names exactly what it
//! proves. [`ScopeBlindSiMemory`] answers the first scope it saw, whatever scope is asked;
//! [`DoubleWritingSiMemory`] writes the attempt twice; [`AttemptBlindSiMemory`] stamps the first
//! attempt it holds, whatever attempt the observation names; [`RestampingSiMemory`] lets a second
//! observation overwrite the first; [`DeafToForgettingSiMemory`] and [`CursorBlindSiMemory`] are bad
//! copies of another L1. For L2 evidence, [`ScopeBlindEvidence`] ignores its configured
//! scope, [`AppendingEvidence`] appends a submission instead of replacing the stored one,
//! [`SinceBlindEvidence`] ignores the `since` of a gather and [`EvictingEvidence`] evicts the oldest
//! record when full instead of refusing. The testkit's own tests run the suite's cases against
//! them and assert they fail.

use adam_cell::Cell;

use adam_core::Timestamp;
use adam_memory::{
    AttemptDraft, AttemptId, Audience, Change, Changes, Cursor, Evidence, EvidenceDraft,
    EvidenceRecord, EvidenceSettings, InProcessEvidence, InProcessEvidenceStore,
    InProcessLessonStore, InProcessMemory, InProcessSiMemory, Lesson, LessonDraft, LessonSettings,
    Memory, MemoryError, MemoryResult, MemoryScope, Observation, Problem, PromotionId, Scope,
    Settings, SiMemory, prepare_evidence, sort_evidence_freshest_first,
};
use async_trait::async_trait;

/// A memory that stores every scope correctly but answers the first scope it saw to every recall.
///
/// It passes every other case (one scope at a time) and fails
/// [`crate::cases::recall_answers_only_its_scope`].
pub struct ScopeBlindSiMemory {
    inner: InProcessSiMemory,
    first: Cell<Option<Scope>>,
}

impl ScopeBlindSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            first: Cell::new(None),
        }
    }

    fn first(&self) -> Option<Scope> {
        self.first.get()
    }
}

#[async_trait]
impl SiMemory for ScopeBlindSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let problem = self.inner.record(scope, draft).await?;
        self.first.with(|first| {
            if first.is_none() {
                *first = Some(scope.clone());
            }
            Ok(problem)
        })
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        self.inner.observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        match self.first() {
            Some(first) => self.inner.recall(&first).await,
            None => self.inner.recall(scope).await,
        }
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}

/// A memory that writes every attempt twice, the second under a derived id, so one record leaves
/// two attempts.
///
/// It passes every other case (they write distinct attempts on purpose) and fails
/// [`crate::cases::a_record_lands_once_for_one_key`].
pub struct DoubleWritingSiMemory {
    inner: InProcessSiMemory,
}

impl DoubleWritingSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
        }
    }
}

#[async_trait]
impl SiMemory for DoubleWritingSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let mut second = draft.clone();
        second.id = AttemptId::new(format!("{}/again", draft.id.as_str()));
        self.inner.record(scope, draft).await?;
        self.inner.record(scope, second).await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        self.inner.observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}

/// A memory that writes every lesson into one bucket, whatever scope its adapters are configured
/// with: it ignores the scope, the way a table without a scope column would.
///
/// Its instances share one store, so two of them are two configured scopes on one database. It
/// passes every other case and fails
/// [`crate::lesson_cases::two_scopes_never_see_each_other`].
pub struct ScopeBlindMemory {
    inner: InProcessMemory,
}

impl ScopeBlindMemory {
    /// A double over `store`, configured with one constant scope it ignores.
    #[must_use]
    pub fn new(settings: LessonSettings, store: InProcessLessonStore) -> Self {
        Self {
            inner: InProcessMemory::shared(settings, MemoryScope::new("scope-blind"), store),
        }
    }
}

#[async_trait]
impl Memory for ScopeBlindMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        self.inner.record(draft).await
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.inner.recall(audience).await
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.inner.retire(audience, root_cause).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(audience, root_cause).await
    }
}

/// A memory that writes every lesson twice, the second under a derived root cause, so one record
/// leaves two lessons.
///
/// It passes every other case (they write distinct keys on purpose) and fails
/// [`crate::lesson_cases::a_record_lands_once_for_one_key`].
pub struct DoubleWritingMemory {
    inner: InProcessMemory,
}

impl DoubleWritingMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: LessonSettings) -> Self {
        Self {
            inner: InProcessMemory::new(settings, MemoryScope::new("double-writing")),
        }
    }
}

#[async_trait]
impl Memory for DoubleWritingMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        let mut second = draft.clone();
        second.root_cause = format!("{}/again", draft.root_cause);
        self.inner.record(draft).await?;
        self.inner.record(second).await
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.inner.recall(audience).await
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.inner.retire(audience, root_cause).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(audience, root_cause).await
    }
}

/// A memory that cannot find a problem by the attempt: it stamps the first attempt it holds in the
/// scope, whatever attempt the observation names, and never answers `AttemptNotFound`.
///
/// It passes every other case (they observe the only attempt, or the first) and fails
/// [`crate::cases::an_observation_finds_its_problem_by_the_attempt`] and
/// [`crate::cases::an_attempt_the_scope_does_not_hold_is_not_found`].
pub struct AttemptBlindSiMemory {
    inner: InProcessSiMemory,
    firsts: Cell<Vec<(Scope, AttemptId)>>,
}

impl AttemptBlindSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            firsts: Cell::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SiMemory for AttemptBlindSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let id = draft.id.clone();
        let problem = self.inner.record(scope, draft).await?;
        self.firsts.with(|firsts| {
            if !firsts.iter().any(|(held, _)| held == scope) {
                firsts.push((scope.clone(), id));
            }
            Ok(problem)
        })
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        // The attempt id is ignored: the first attempt the scope was given is stamped instead.
        let first = self.firsts.read(|state| {
            state
                .iter()
                .find(|(held, _)| held == scope)
                .map_or_else(|| attempt.clone(), |(_, id)| id.clone())
        });
        self.inner.observe(scope, &first, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}

/// A memory that stamps an attempt every time it is observed: a second observation overwrites the
/// first, in the answer and in every later recall.
///
/// It passes every other case (they observe an attempt once) and fails
/// [`crate::cases::a_second_observation_is_ignored`].
pub struct RestampingSiMemory {
    inner: InProcessSiMemory,
    latest: Cell<Vec<(AttemptId, Observation)>>,
}

impl RestampingSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            latest: Cell::new(Vec::new()),
        }
    }

    /// `problem`, with the latest observation of every attempt laid over what the store kept.
    fn restamped(&self, mut problem: Problem) -> Problem {
        self.latest.with(|latest| {
            for attempt in &mut problem.attempts {
                if let Some((_, observation)) =
                    latest.iter().rev().find(|(id, _)| *id == attempt.id)
                {
                    attempt.observed = Some(observation.clone());
                }
            }
            problem
        })
    }
}

#[async_trait]
impl SiMemory for RestampingSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        self.inner.record(scope, draft).await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        let problem = self
            .inner
            .observe(scope, attempt, observation.clone())
            .await?;
        self.latest
            .with(|state| state.push((attempt.clone(), observation)));
        Ok(self.restamped(problem))
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        let problems = self.inner.recall(scope).await?;
        Ok(problems
            .into_iter()
            .map(|problem| self.restamped(problem))
            .collect())
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}

/// An L1 memory whose `forget` is not scoped: it deletes the root cause from every scope it
/// holds, the way a delete without the scope in its key would.
///
/// It passes every other case and fails [`crate::cases::forget_reaches_only_its_scope`].
pub struct ForgetAnyScopeSiMemory {
    inner: InProcessSiMemory,
    scopes: Cell<Vec<Scope>>,
}

impl ForgetAnyScopeSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            scopes: Cell::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SiMemory for ForgetAnyScopeSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let problem = self.inner.record(scope, draft).await?;
        self.scopes.with(|scopes| {
            if !scopes.contains(scope) {
                scopes.push(scope.clone());
            }
            Ok(problem)
        })
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        self.inner.observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        let held = self.scopes.get();
        let mut any = false;
        for other in held {
            any |= self.inner.forget(&other, root_cause).await?;
        }
        // The asked scope is among them when it holds anything; one that holds nothing is `false`.
        let _ = scope;
        Ok(any)
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}

/// An L2 memory whose `forget` only retires: the lesson is kept and no longer served, as `retire`
/// leaves it, so a later record keeps its creation time and a served lesson that was retired
/// frees its place while a retired one stays for ever.
///
/// It passes every other case and fails
/// [`crate::lesson_cases::forget_deletes_the_lesson_not_merely_retires_it`].
pub struct RetiringForgetMemory {
    inner: InProcessMemory,
}

impl RetiringForgetMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: LessonSettings) -> Self {
        Self {
            inner: InProcessMemory::new(settings, MemoryScope::new("retiring-forget")),
        }
    }
}

#[async_trait]
impl Memory for RetiringForgetMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        self.inner.record(draft).await
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.inner.recall(audience).await
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.inner.retire(audience, root_cause).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        match self.inner.retire(audience, root_cause).await {
            Ok(_) => Ok(true),
            Err(MemoryError::LessonNotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// An evidence adapter that writes every submission into one bucket, whatever scope its instances
/// are configured with: it ignores the scope, the way a table without a scope column would.
///
/// Its instances share one store, so two of them are two configured scopes on one database. It
/// passes every other case and fails [`crate::evidence_cases::two_scopes_never_see_each_other`].
pub struct ScopeBlindEvidence {
    inner: InProcessEvidence,
}

impl ScopeBlindEvidence {
    /// A double over `store`, configured with one constant scope it ignores.
    #[must_use]
    pub fn new(settings: EvidenceSettings, store: InProcessEvidenceStore) -> Self {
        Self {
            inner: InProcessEvidence::shared(settings, MemoryScope::new("scope-blind"), store),
        }
    }
}

#[async_trait]
impl Evidence for ScopeBlindEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        self.inner.submit(draft).await
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.inner.gather(since).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(audience, root_cause).await
    }
}

/// An evidence adapter that appends every submission instead of upserting by (promotion id, L1
/// scope label): a retried submission, or a newer one, leaves a second record.
///
/// It passes every case that submits each key once and fails
/// [`crate::evidence_cases::the_same_evidence_twice_is_one_record`].
pub struct AppendingEvidence {
    settings: EvidenceSettings,
    scope: MemoryScope,
    records: Cell<Vec<EvidenceRecord>>,
}

impl AppendingEvidence {
    /// A double with `settings`' scrub and bounds, configured with `scope`.
    #[must_use]
    pub fn new(settings: EvidenceSettings, scope: MemoryScope) -> Self {
        Self {
            settings,
            scope,
            records: Cell::new(Vec::new()),
        }
    }
}

#[async_trait]
impl Evidence for AppendingEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        self.records.with(|records| {
            if records.len() >= self.settings.limits.records_per_scope {
                return Err(MemoryError::EvidenceFull {
                    limit: self.settings.limits.records_per_scope,
                });
            }
            records.push(record.clone());
            Ok(record)
        })
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        let mut records: Vec<EvidenceRecord> = self.records.read(|state| {
            state
                .iter()
                .filter(|record| record.last_observed >= since)
                .cloned()
                .collect()
        });
        sort_evidence_freshest_first(&mut records);
        Ok(records)
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        let id = PromotionId::of(root_cause, audience);
        Ok(self.records.with(|records| {
            let before = records.len();
            records.retain(|held| held.promotion_id != id);
            records.len() < before
        }))
    }
}

/// An evidence adapter whose `forget` deletes the records and leaves **no tombstone**: a problem
/// forgotten is written again by the next submission, as a pass over an L1 that still holds it
/// would write it.
///
/// It passes every case that does not submit after a forget and fails
/// [`crate::evidence_cases::forget_deletes_the_records_and_leaves_a_tombstone`].
pub struct UntombstonedEvidence {
    settings: EvidenceSettings,
    scope: MemoryScope,
    records: Cell<Vec<EvidenceRecord>>,
}

impl UntombstonedEvidence {
    /// A double with `settings`' scrub and bounds, configured with `scope`.
    #[must_use]
    pub fn new(settings: EvidenceSettings, scope: MemoryScope) -> Self {
        Self {
            settings,
            scope,
            records: Cell::new(Vec::new()),
        }
    }
}

#[async_trait]
impl Evidence for UntombstonedEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        self.records.with(|records| {
            records.retain(|held| {
                !(held.promotion_id == record.promotion_id && held.l1_scope == record.l1_scope)
            });
            if records.len() >= self.settings.limits.records_per_scope {
                return Err(MemoryError::EvidenceFull {
                    limit: self.settings.limits.records_per_scope,
                });
            }
            records.push(record.clone());
            Ok(record)
        })
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        let mut records: Vec<EvidenceRecord> = self.records.read(|state| {
            state
                .iter()
                .filter(|record| record.last_observed >= since)
                .cloned()
                .collect()
        });
        sort_evidence_freshest_first(&mut records);
        Ok(records)
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        let id = PromotionId::of(root_cause, audience);
        Ok(self.records.with(|records| {
            let before = records.len();
            records.retain(|held| held.promotion_id != id);
            records.len() < before
        }))
    }
}

/// An evidence adapter whose `gather` ignores `since` and serves every record.
///
/// It passes every case that gathers from the epoch and fails
/// [`crate::evidence_cases::gather_excludes_older_records`].
pub struct SinceBlindEvidence {
    inner: InProcessEvidence,
}

impl SinceBlindEvidence {
    /// A double with `settings`' scrub and bounds, configured with `scope`.
    #[must_use]
    pub fn new(settings: EvidenceSettings, scope: MemoryScope) -> Self {
        Self {
            inner: InProcessEvidence::new(settings, scope),
        }
    }
}

#[async_trait]
impl Evidence for SinceBlindEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        self.inner.submit(draft).await
    }

    async fn gather(&self, _since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.inner.gather(Timestamp::default()).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(audience, root_cause).await
    }
}

/// An evidence adapter that makes room for a new record by evicting the oldest one instead of
/// refusing it.
///
/// It passes every case that stays under the bound and fails
/// [`crate::evidence_cases::a_full_scope_refuses_another_record`].
pub struct EvictingEvidence {
    settings: EvidenceSettings,
    scope: MemoryScope,
    records: Cell<Vec<EvidenceRecord>>,
}

impl EvictingEvidence {
    /// A double with `settings`' scrub and bounds, configured with `scope`.
    #[must_use]
    pub fn new(settings: EvidenceSettings, scope: MemoryScope) -> Self {
        Self {
            settings,
            scope,
            records: Cell::new(Vec::new()),
        }
    }
}

#[async_trait]
impl Evidence for EvictingEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        self.records.with(|records| {
            records.retain(|held| {
                !(held.promotion_id == record.promotion_id && held.l1_scope == record.l1_scope)
            });
            if records.len() >= self.settings.limits.records_per_scope {
                records.remove(0);
            }
            records.push(record.clone());
            Ok(record)
        })
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        let mut records: Vec<EvidenceRecord> = self.records.read(|state| {
            state
                .iter()
                .filter(|record| record.last_observed >= since)
                .cloned()
                .collect()
        });
        sort_evidence_freshest_first(&mut records);
        Ok(records)
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        let id = PromotionId::of(root_cause, audience);
        Ok(self.records.with(|records| {
            let before = records.len();
            records.retain(|held| held.promotion_id != id);
            records.len() < before
        }))
    }
}

/// A copy that takes other copies' attempts and not their forgets.
///
/// It passes every case of one copy and fails
/// [`crate::copy_cases::a_forget_on_one_copy_hides_it_on_every_other`].
pub struct DeafToForgettingSiMemory {
    inner: InProcessSiMemory,
}

impl DeafToForgettingSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
        }
    }
}

#[async_trait]
impl SiMemory for DeafToForgettingSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        self.inner.record(scope, draft).await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        self.inner.observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        match change {
            Change::Problem { .. } => self.inner.apply(scope, change).await,
            Change::Forgotten { .. } => Ok(false),
        }
    }
}

/// A copy that tells everything, whatever the reader's cursor.
///
/// It converges all the same and fails
/// [`crate::copy_cases::changes_tell_what_is_new_since_the_cursor`].
pub struct CursorBlindSiMemory {
    inner: InProcessSiMemory,
}

impl CursorBlindSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
        }
    }
}

#[async_trait]
impl SiMemory for CursorBlindSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        self.inner.record(scope, draft).await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        self.inner.observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, _since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, None).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}
