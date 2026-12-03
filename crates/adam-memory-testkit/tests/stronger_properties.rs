//! ADR 0095, T6: the in-process references of the three memory ports against their models.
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

async fn make_memory(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    Arc::new(InProcessMemory::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessLessonStore::clone(lessons()),
    ))
}

async fn make_si_memory(plan: &Plan) -> DynSiMemory {
    Arc::new(InProcessSiMemory::new(plan.settings.clone()))
}

async fn make_evidence(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    Arc::new(InProcessEvidence::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessEvidenceStore::clone(records()),
    ))
}

adam_memory_testkit::memory_properties!(make_memory);
adam_memory_testkit::si_memory_properties!(make_si_memory);
adam_memory_testkit::evidence_properties!(make_evidence);
