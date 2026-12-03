//! ADR 0095, T6: the concurrency cases against the in-process references (one store, named twice).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_cell::OnceCell;
use adam_memory::{
    DynEvidence, DynMemory, DynSiMemory, InProcessEvidence, InProcessEvidenceStore,
    InProcessLessonStore, InProcessMemory, InProcessSiMemory, MemoryScope,
};
use adam_memory_testkit::{EvidencePlan, LessonPlan, Plan};

fn lessons() -> &'static InProcessLessonStore {
    static STORE: OnceCell<InProcessLessonStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessLessonStore::new)
}

fn records() -> &'static InProcessEvidenceStore {
    static STORE: OnceCell<InProcessEvidenceStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessEvidenceStore::new)
}

fn si_memory() -> &'static DynSiMemory {
    static MEMORY: OnceCell<DynSiMemory> = OnceCell::const_new();
    adam_cell::get_or_init(&MEMORY, || -> DynSiMemory {
        Arc::new(InProcessSiMemory::new(
            adam_memory_testkit::stronger::races::si_plan().settings,
        ))
    })
}

async fn make_memory(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    Arc::new(InProcessMemory::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessLessonStore::clone(lessons()),
    ))
}

/// One memory holds every scope of every case (the cases name their scopes afresh), so the two handles are one.
async fn make_si_memory(_plan: &Plan) -> DynSiMemory {
    Arc::clone(si_memory())
}

async fn make_evidence(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    Arc::new(InProcessEvidence::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessEvidenceStore::clone(records()),
    ))
}

mod memory {
    adam_memory_testkit::memory_races!(super::make_memory);
}

mod si_memory {
    adam_memory_testkit::si_memory_races!(super::make_si_memory);
}

mod evidence {
    adam_memory_testkit::evidence_races!(super::make_evidence);
}
