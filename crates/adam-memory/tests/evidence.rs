//! The evidence conformance suite against the in-process reference, over one shared store so the
//! two-scope case is real: two adapters with two configured scopes read one store.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use adam_cell::OnceCell;
use std::sync::Arc;

use adam_memory::{DynEvidence, InProcessEvidence, InProcessEvidenceStore, MemoryScope};
use adam_memory_testkit::EvidencePlan;

fn store() -> &'static InProcessEvidenceStore {
    static STORE: OnceCell<InProcessEvidenceStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessEvidenceStore::new)
}

async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    Arc::new(InProcessEvidence::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessEvidenceStore::clone(store()),
    ))
}

adam_memory_testkit::evidence_conformance!(crate::make);
