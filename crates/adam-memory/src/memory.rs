//! [`InProcessSiMemory`]: the reference L1 adapter, in the process's memory.
//!
//! It is the double a test and a host with no folder use; it follows the same rules as the
//! in-folder adapter (`Shelf`'s, the scrub, the marker, the bounds, the agent-scope check), so the
//! conformance suite proves the rules, not one adapter's storage.

use adam_cell::Cell;
use std::collections::BTreeMap;

use adam_core::Timestamp;

use async_trait::async_trait;

use crate::shelf::Shelf;
use crate::validate::{prepare, prepare_observation};
use crate::{
    AttemptDraft, AttemptId, Change, Changes, Cursor, MemoryResult, Observation, Origin, Problem,
    Scope, Settings, SiMemory,
};

/// An L1 memory in a `BTreeMap`, keyed by the scope's canonical key.
pub struct InProcessSiMemory {
    settings: Settings,
    origin: Origin,
    scopes: Cell<BTreeMap<String, (Scope, Shelf)>>,
}

impl InProcessSiMemory {
    /// An empty memory with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            origin: Origin::random(),
            scopes: Cell::new(BTreeMap::new()),
        }
    }

    /// The settings it was built with.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Run `work` on the shelf of `scope`, an empty one when nothing was written to it.
    fn on<T>(
        &self,
        scope: &Scope,
        work: impl FnOnce(&mut Shelf) -> MemoryResult<T>,
    ) -> MemoryResult<T> {
        self.scopes.with(|scopes| {
            let (_, shelf) = scopes
                .entry(scope.key())
                .or_insert_with(|| (scope.clone(), Shelf::new(self.origin.clone())));
            work(shelf)
        })
    }
}

#[async_trait]
impl SiMemory for InProcessSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let now = Timestamp::now();
        let prepared = prepare(scope, draft, &self.settings, now)?;
        self.on(scope, |shelf| {
            Ok(shelf.record(prepared, &self.settings.limits, now)?.answer)
        })
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        let now = Timestamp::now();
        let observation = prepare_observation(scope, observation, &self.settings)?;
        self.on(scope, |shelf| {
            let done = shelf.observe(attempt, observation, &self.settings.limits, now)?;
            Ok(done.answer)
        })
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        scope.validate()?;
        self.on(scope, |shelf| Ok(shelf.recall(&self.settings.limits)))
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        scope.validate()?;
        self.on(scope, |shelf| Ok(shelf.sweep(before).answer))
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        scope.validate()?;
        self.on(scope, |shelf| {
            Ok(shelf.forget(root_cause, Timestamp::now()).answer)
        })
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        Ok(self.scopes.read(|scopes| {
            scopes
                .values()
                .filter(|(_, shelf)| shelf.holds_a_problem())
                .map(|(scope, _)| scope.clone())
                .collect()
        }))
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        scope.validate()?;
        self.on(scope, |shelf| Ok(shelf.changes(since)))
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        scope.validate()?;
        self.on(scope, |shelf| {
            let now = Timestamp::now();
            Ok(shelf.apply(scope, change, &self.settings, now)?.answer)
        })
    }
}
