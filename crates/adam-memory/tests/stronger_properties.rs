//! ADR 0095, T6: the in-folder L1 adapter against the reference model of `SiMemory`.
//!
//! Every case builds a folder of its own (a temporary directory the adapter owns until the case ends).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    AttemptDraft, AttemptId, Change, Changes, Cursor, DynSiMemory, FolderSiMemory, MemoryResult,
    Observation, Problem, Scope, SiMemory,
};
use adam_memory_testkit::Plan;
use async_trait::async_trait;

/// A folder adapter that keeps its temporary directory alive.
struct Held {
    inner: FolderSiMemory,
    _dir: tempfile::TempDir,
}

#[async_trait]
impl SiMemory for Held {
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
        self.inner.apply(scope, change).await
    }
}

async fn make(plan: &Plan) -> DynSiMemory {
    let dir = tempfile::tempdir().unwrap();
    let inner = FolderSiMemory::open(dir.path(), plan.settings.clone()).unwrap();
    Arc::new(Held { inner, _dir: dir })
}

adam_memory_testkit::si_memory_properties!(make);
