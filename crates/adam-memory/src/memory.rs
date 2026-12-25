//! [`InProcessSiMemory`]: the reference L1 adapter, in the process's memory.
//!
//! It is the double a test and a host with no folder use; it follows the same rules as the
//! in-folder adapter (the scrub, the marker, the bounds, the agent-scope check), so the conformance
//! suite proves the rules, not one adapter's storage.

use adam_cell::Cell;
use std::collections::BTreeMap;

use adam_core::Timestamp;

use async_trait::async_trait;

use crate::validate::{prepare, prepare_observation};
use crate::{
    AttemptDraft, AttemptId, MemoryError, MemoryResult, Observation, Problem, Scope, Settings,
    SiMemory,
};

/// One scope and its problems, by root cause.
struct Held {
    scope: Scope,
    problems: BTreeMap<String, Problem>,
}

/// An L1 memory in a `BTreeMap`, keyed by the scope's canonical key and the root cause.
pub struct InProcessSiMemory {
    settings: Settings,
    scopes: Cell<BTreeMap<String, Held>>,
}

impl InProcessSiMemory {
    /// An empty memory with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            scopes: Cell::new(BTreeMap::new()),
        }
    }

    /// The settings it was built with.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
}

#[async_trait]
impl SiMemory for InProcessSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        scope.validate()?;
        let now = Timestamp::now();
        let prepared = prepare(scope, draft, &self.settings, now)?;
        self.scopes.with(|scopes| {
            let problems = &mut scopes
                .entry(scope.key())
                .or_insert_with(|| Held {
                    scope: scope.clone(),
                    problems: BTreeMap::new(),
                })
                .problems;
            if let Some(existing) = problems.get(&prepared.root_cause) {
                if existing
                    .attempts
                    .iter()
                    .any(|attempt| attempt.id == prepared.attempt.id)
                {
                    // A retried write lands once: the first one is the record.
                    return Ok(existing.clone());
                }
            } else if problems.len() >= self.settings.limits.problems_per_scope {
                return Err(MemoryError::ScopeFull {
                    limit: self.settings.limits.problems_per_scope,
                });
            }
            let problem = problems
                .entry(prepared.root_cause.clone())
                .or_insert_with(|| Problem::new(prepared.root_cause, now));
            problem.push(prepared.attempt, &self.settings.limits, now)?;
            Ok(problem.clone())
        })
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        scope.validate()?;
        let now = Timestamp::now();
        let observation = prepare_observation(scope, observation, &self.settings)?;
        self.scopes.with(|scopes| {
            let problem = scopes
                .get_mut(&scope.key())
                .and_then(|held| {
                    held.problems
                        .values_mut()
                        .find(|problem| problem.attempts.iter().any(|stored| stored.id == *attempt))
                })
                .ok_or_else(|| MemoryError::AttemptNotFound(attempt.to_string()))?;
            if let Some(stored) = problem
                .attempts
                .iter_mut()
                .find(|stored| stored.id == *attempt)
                .filter(|stored| stored.observed.is_none())
            {
                stored.observed = Some(observation);
                stored.observed_at = Some(now);
                problem.updated = now;
            }
            Ok(problem.clone())
        })
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        scope.validate()?;
        self.scopes.with(|scopes| {
            let mut problems: Vec<Problem> = scopes
                .get(&scope.key())
                .map(|held| held.problems.values().cloned().collect())
                .unwrap_or_default();
            crate::sort_newest_first(&mut problems);
            Ok(problems)
        })
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        scope.validate()?;
        self.scopes.with(|scopes| {
            let Some(held) = scopes.get_mut(&scope.key()) else {
                return Ok(0);
            };
            let mut removed = 0_u64;
            held.problems.retain(|_, problem| {
                let kept = problem.attempts.len();
                problem
                    .attempts
                    .retain(|attempt| attempt.recorded >= before);
                removed += (kept - problem.attempts.len()) as u64;
                !problem.attempts.is_empty()
            });
            Ok(removed)
        })
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        scope.validate()?;
        self.scopes.with(|scopes| {
            Ok(scopes
                .get_mut(&scope.key())
                .is_some_and(|held| held.problems.remove(root_cause).is_some()))
        })
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        Ok(self.scopes.read(|scopes| {
            scopes
                .values()
                .filter(|held| !held.problems.is_empty())
                .map(|held| held.scope.clone())
                .collect()
        }))
    }
}
