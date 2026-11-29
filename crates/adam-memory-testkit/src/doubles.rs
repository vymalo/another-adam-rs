//! The doubles the conformance suite must reject.
//!
//! Each one is correct but for one rule, so a case that fails against it names exactly what it
//! proves. [`ScopeBlindSiMemory`] answers the first scope it saw, whatever scope is asked;
//! [`DoubleWritingSiMemory`] writes the attempt twice; [`AttemptBlindSiMemory`] stamps the first
//! attempt it holds, whatever attempt the observation names; [`RestampingSiMemory`] lets a second
//! observation overwrite the first. The testkit's own tests run the suite's
//! cases against them and assert they fail.

use std::sync::{Mutex, PoisonError};

use adam_core::Timestamp;
use adam_memory::{
    AttemptDraft, AttemptId, Audience, InProcessLessonStore, InProcessMemory, InProcessSiMemory,
    Lesson, LessonDraft, LessonSettings, Memory, MemoryResult, MemoryScope, Observation, Problem,
    Scope, Settings, SiMemory,
};
use async_trait::async_trait;

/// A memory that stores every scope correctly but answers the first scope it saw to every recall.
///
/// It passes every other case (one scope at a time) and fails
/// [`crate::cases::recall_answers_only_its_scope`].
pub struct ScopeBlindSiMemory {
    inner: InProcessSiMemory,
    first: Mutex<Option<Scope>>,
}

impl ScopeBlindSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            first: Mutex::new(None),
        }
    }

    fn first(&self) -> Option<Scope> {
        self.first
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl SiMemory for ScopeBlindSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let problem = self.inner.record(scope, draft).await?;
        let mut first = self.first.lock().unwrap_or_else(PoisonError::into_inner);
        if first.is_none() {
            *first = Some(scope.clone());
        }
        Ok(problem)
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
}

/// A memory that cannot find a problem by the attempt: it stamps the first attempt it holds in the
/// scope, whatever attempt the observation names, and never answers `AttemptNotFound`.
///
/// It passes every other case (they observe the only attempt, or the first) and fails
/// [`crate::cases::an_observation_finds_its_problem_by_the_attempt`] and
/// [`crate::cases::an_attempt_the_scope_does_not_hold_is_not_found`].
pub struct AttemptBlindSiMemory {
    inner: InProcessSiMemory,
    firsts: Mutex<Vec<(Scope, AttemptId)>>,
}

impl AttemptBlindSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            firsts: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SiMemory for AttemptBlindSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let id = draft.id.clone();
        let problem = self.inner.record(scope, draft).await?;
        let mut firsts = self.firsts.lock().unwrap_or_else(PoisonError::into_inner);
        if !firsts.iter().any(|(held, _)| held == scope) {
            firsts.push((scope.clone(), id));
        }
        Ok(problem)
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        // The attempt id is ignored: the first attempt the scope was given is stamped instead.
        let first = self
            .firsts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(held, _)| held == scope)
            .map_or_else(|| attempt.clone(), |(_, id)| id.clone());
        self.inner.observe(scope, &first, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }
}

/// A memory that stamps an attempt every time it is observed: a second observation overwrites the
/// first, in the answer and in every later recall.
///
/// It passes every other case (they observe an attempt once) and fails
/// [`crate::cases::a_second_observation_is_ignored`].
pub struct RestampingSiMemory {
    inner: InProcessSiMemory,
    latest: Mutex<Vec<(AttemptId, Observation)>>,
}

impl RestampingSiMemory {
    /// A double with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            inner: InProcessSiMemory::new(settings),
            latest: Mutex::new(Vec::new()),
        }
    }

    /// `problem`, with the latest observation of every attempt laid over what the store kept.
    fn restamped(&self, mut problem: Problem) -> Problem {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        for attempt in &mut problem.attempts {
            if let Some((_, observation)) = latest.iter().rev().find(|(id, _)| *id == attempt.id) {
                attempt.observed = Some(observation.clone());
            }
        }
        problem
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
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((attempt.clone(), observation));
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
}
