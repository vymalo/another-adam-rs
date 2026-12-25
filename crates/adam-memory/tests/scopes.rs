//! Two scopes opened from one store: the in-process references keep them apart, and an opener that
//! ignores the scope is what the suite must reject. The folder keeps going past a damaged scope.

#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_memory::{
    DynMemory, FolderSiMemory, InProcessEvidence, InProcessMemory, MemoryScope, MemoryScopes,
    Place, Reader, Scope, SiMemory as _,
};
use adam_memory_testkit::{EvidencePlan, LessonPlan, Plan, draft, memory_scope, scopes_cases};

fn lessons() -> InProcessMemory {
    InProcessMemory::new(LessonPlan::default().settings, memory_scope("configured"))
}

#[tokio::test]
async fn the_in_process_references_keep_scopes_apart() {
    scopes_cases::lessons_opened_from_one_store_are_apart(Arc::new(lessons())).await;
    let evidence =
        InProcessEvidence::new(EvidencePlan::default().settings, memory_scope("configured"));
    scopes_cases::evidence_opened_from_one_store_is_apart(Arc::new(evidence)).await;
}

/// Opens the configured scope whatever it is asked for.
struct Blind(DynMemory);

impl MemoryScopes for Blind {
    fn open(&self, _scope: &MemoryScope) -> DynMemory {
        self.0.clone()
    }
}

#[tokio::test]
#[should_panic(expected = "a lesson of another scope was served")]
async fn an_opener_that_ignores_the_scope_is_rejected() {
    scopes_cases::lessons_opened_from_one_store_are_apart(Arc::new(Blind(Arc::new(lessons()))))
        .await;
}

/// One person's damaged file does not hide the other people's scopes, and a copied directory is
/// nobody's.
#[tokio::test]
async fn the_folder_lists_past_a_damaged_and_a_copied_scope() {
    let dir = tempfile::tempdir().unwrap();
    let memory = FolderSiMemory::open(dir.path(), Plan::default().settings).unwrap();
    let [ada, ben] = ["ada", "ben"].map(|name| Scope::of(&Reader::new(name), &Place::Person));
    memory
        .record(&ada, draft("a root cause", "a"))
        .await
        .unwrap();
    let hers = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap();
    let file = std::fs::read_dir(&hers)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let copy = dir.path().join("copied");
    std::fs::create_dir(&copy).unwrap();
    std::fs::copy(&file, copy.join("a.json")).unwrap();
    assert_eq!(memory.scopes().await.unwrap(), std::slice::from_ref(&ada));

    memory
        .record(&ben, draft("a root cause", "b"))
        .await
        .unwrap();
    std::fs::write(&file, "{").unwrap();
    assert_eq!(memory.scopes().await.unwrap(), std::slice::from_ref(&ben));
    assert!(memory.recall(&ada).await.is_err(), "a recall says why");
}
