//! Adapters that break one rule, which the stronger suites must catch (ADR 0095, T6: "the model catches a limit checked
//! after the write").
//!
//! Each is a decorator over an in-process reference built with **no bound of its own**, so the only bound is the
//! decorator's, and it is checked wrongly:
//!
//! * [`Mutation::AfterTheWrite`] writes first and checks the bound afterwards, and a write that went over **stays written** while
//!   its caller is told it was refused: the refusal changes something. A sequence of writes finds it (the model says a
//!   refused write changes nothing), and so do racing writers (the stored state is over the bound).
//! * [`Mutation::CheckThenWrite`] checks before the write, correctly, but in a step of its own with a pause before the
//!   write: one caller at a time sees the right answers (the L2 mutant agrees with the model on every sequence), and
//!   **racing writers all pass the check** before any of them writes. Only the race suites find it.
//!
//! The testkit's own tests (`tests/stronger_mutations.rs`) run the properties and the races against them and assert they
//! fail, with the message that names the divergence.

use std::time::Duration;

use adam_core::Timestamp;
use adam_memory::{
    AttemptDraft, AttemptId, Audience, Change, Changes, Cursor, Evidence, EvidenceDraft,
    EvidenceLimits, EvidenceRecord, EvidenceSettings, InProcessEvidence, InProcessMemory,
    InProcessSiMemory, Lesson, LessonDraft, LessonLimits, LessonSettings, Limits, Memory,
    MemoryError, MemoryResult, MemoryScope, Observation, Problem, Scope, Settings, SiMemory,
};
use async_trait::async_trait;

/// The bound of a mutant's decorator over a reference with none.
const UNBOUNDED: usize = usize::MAX / 4;

/// How a decorator checks the bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mutation {
    /// Write, then count, then refuse when over: the write stays.
    AfterTheWrite,
    /// Count, pause, then write: the check and the write are two steps.
    CheckThenWrite,
}

/// A pause long enough that racing writers have all passed the check.
const PAUSE: Duration = Duration::from_millis(5);

/// An L2 memory that checks the audience bound wrongly ([`Mutation`]).
pub struct MutantMemory {
    inner: InProcessMemory,
    limit: usize,
    mutation: Mutation,
}

impl MutantMemory {
    /// A mutant of `mutation` with `settings`' scrub and bound, on its own store.
    #[must_use]
    pub fn new(settings: &LessonSettings, scope: MemoryScope, mutation: Mutation) -> Self {
        Self::over(
            settings,
            scope,
            mutation,
            adam_memory::InProcessLessonStore::new(),
        )
    }

    /// A mutant over a shared `store`, so two of them are two handles (or two scopes) on one store.
    #[must_use]
    pub fn over(
        settings: &LessonSettings,
        scope: MemoryScope,
        mutation: Mutation,
        store: adam_memory::InProcessLessonStore,
    ) -> Self {
        let mut limits: LessonLimits = settings.limits;
        let limit = limits.lessons_per_audience;
        limits.lessons_per_audience = UNBOUNDED;
        Self {
            inner: InProcessMemory::shared(
                LessonSettings::new(settings.scrubber.clone()).with_limits(limits),
                scope,
                store,
            ),
            limit,
            mutation,
        }
    }
}

#[async_trait]
impl Memory for MutantMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        let audience = draft.audience.clone();
        match self.mutation {
            Mutation::AfterTheWrite => {
                let lesson = self.inner.record(draft).await?;
                if self.inner.recall(&audience).await?.len() > self.limit {
                    return Err(MemoryError::AudienceFull { limit: self.limit });
                }
                Ok(lesson)
            }
            Mutation::CheckThenWrite => {
                let served = self.inner.recall(&audience).await?;
                tokio::time::sleep(PAUSE).await;
                let already = served.iter().any(|l| l.root_cause == draft.root_cause);
                if !already && served.len() >= self.limit {
                    return Err(MemoryError::AudienceFull { limit: self.limit });
                }
                self.inner.record(draft).await
            }
        }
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

/// An L1 memory that checks the scope's problem bound wrongly ([`Mutation`]).
pub struct MutantSiMemory {
    inner: std::sync::Arc<InProcessSiMemory>,
    limit: usize,
    mutation: Mutation,
}

impl MutantSiMemory {
    /// A mutant of `mutation` with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: &Settings, mutation: Mutation) -> Self {
        let mut limits: Limits = settings.limits;
        let limit = limits.problems_per_scope;
        limits.problems_per_scope = UNBOUNDED;
        Self {
            inner: std::sync::Arc::new(InProcessSiMemory::new(
                Settings::new(settings.scrubber.clone()).with_limits(limits),
            )),
            limit,
            mutation,
        }
    }
}

#[async_trait]
impl SiMemory for MutantSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        match self.mutation {
            Mutation::AfterTheWrite => {
                let problem = self.inner.record(scope, draft).await?;
                if self.inner.recall(scope).await?.len() > self.limit {
                    return Err(MemoryError::ScopeFull { limit: self.limit });
                }
                Ok(problem)
            }
            Mutation::CheckThenWrite => {
                let held = self.inner.recall(scope).await?;
                tokio::time::sleep(PAUSE).await;
                let known = held.iter().any(|p| p.root_cause == draft.root_cause);
                if !known && held.len() >= self.limit {
                    return Err(MemoryError::ScopeFull { limit: self.limit });
                }
                self.inner.record(scope, draft).await
            }
        }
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

/// An evidence adapter that checks the scope's record bound wrongly ([`Mutation`]).
pub struct MutantEvidence {
    inner: InProcessEvidence,
    limit: usize,
    mutation: Mutation,
}

impl MutantEvidence {
    /// A mutant of `mutation` with `settings`' scrub and bound, over a shared `store`.
    #[must_use]
    pub fn over(
        settings: &EvidenceSettings,
        scope: MemoryScope,
        mutation: Mutation,
        store: adam_memory::InProcessEvidenceStore,
    ) -> Self {
        let mut limits: EvidenceLimits = settings.limits;
        let limit = limits.records_per_scope;
        limits.records_per_scope = UNBOUNDED;
        Self {
            inner: InProcessEvidence::shared(
                EvidenceSettings::new(settings.scrubber.clone()).with_limits(limits),
                scope,
                store,
            ),
            limit,
            mutation,
        }
    }
}

#[async_trait]
impl Evidence for MutantEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        match self.mutation {
            Mutation::AfterTheWrite => {
                let record = self.inner.submit(draft).await?;
                if self.inner.gather(Timestamp::UNIX_EPOCH).await?.len() > self.limit {
                    return Err(MemoryError::EvidenceFull { limit: self.limit });
                }
                Ok(record)
            }
            Mutation::CheckThenWrite => {
                let held = self.inner.gather(Timestamp::UNIX_EPOCH).await?;
                tokio::time::sleep(PAUSE).await;
                let known = held
                    .iter()
                    .any(|r| r.l1_scope == draft.l1_scope && r.audience == draft.audience);
                if !known && held.len() >= self.limit {
                    return Err(MemoryError::EvidenceFull { limit: self.limit });
                }
                self.inner.submit(draft).await
            }
        }
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.inner.gather(since).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(audience, root_cause).await
    }
}
