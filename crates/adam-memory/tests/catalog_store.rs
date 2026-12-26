//! The catalog suite against [`StoreCatalog`] over the in-process stores and over a folder. The
//! database adapters run the same suite.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    CatalogQuery, DynSiMemory, EvidenceDraft, EvidenceSource, FolderSiMemory, InProcessEvidence,
    InProcessMemory, InProcessSiMemory, MemoryCatalog as _, MemoryError, Place, ProjectRole,
    Reader, Scope, StatedMembers, StoreCatalog, Tier,
};
use adam_memory_testkit::{
    CatalogHarness as _, EvidencePlan, LessonPlan, Plan, StoreHarness, catalog_entry, memory_scope,
};

fn over(l1: DynSiMemory) -> StoreHarness {
    StoreHarness::new(
        l1,
        InProcessMemory::new(LessonPlan::default().settings, memory_scope("-")),
        InProcessEvidence::new(EvidencePlan::default().settings, memory_scope("-")),
    )
}

mod in_process {
    use super::*;

    async fn make() -> StoreHarness {
        over(Arc::new(InProcessSiMemory::new(Plan::default().settings)))
    }

    adam_memory_testkit::store_catalog_conformance!(super::make);
}

mod folder {
    use super::*;

    async fn make() -> StoreHarness {
        let dir = tempfile::tempdir().unwrap();
        let l1 = FolderSiMemory::open(dir.path(), Plan::default().settings).unwrap();
        over(Arc::new(l1)).holding(dir)
    }

    adam_memory_testkit::store_catalog_conformance!(super::make);
}

/// In a project a member takes back what one agent learned from their own messages. Once another
/// agent met the same problem it is not theirs alone, though this agent's L1 says nothing of it.
#[tokio::test]
async fn a_member_does_not_take_what_another_agent_also_learned() {
    let harness = over(Arc::new(InProcessSiMemory::new(Plan::default().settings)));
    let project = Place::Project("p-1".to_owned());
    let (ada, ben) = (Reader::new("ada"), Reader::new("ben"));
    harness
        .set_member("p-1", &ada, Some(ProjectRole::Member))
        .await;
    let entry = catalog_entry(Tier::Local, "the form was refused", 1);
    harness.attempt(&ada, &project, &entry, Some("c-1")).await;
    let catalog = harness.catalog();
    let query = CatalogQuery::default();
    let page = catalog.list(&ada, &project, &query).await.unwrap();
    assert!(page.entries[0].can_forget);

    let audience = Scope::of(&ben, &project).audience();
    let now = Timestamp::now();
    let draft = EvidenceDraft::new(audience, "l1:other", &entry.root_cause, now, now)
        .remedy(&entry.remedy)
        .counts(1, 0, 1, 1)
        .sources(vec![EvidenceSource::new(
            "host:c-2",
            Some("coder".to_owned()),
            now,
        )]);
    let (_, evidence) = harness.l2(&ben, &project);
    evidence.submit(draft).await.unwrap();
    let page = catalog.list(&ada, &project, &query).await.unwrap();
    assert!(!page.entries[0].can_forget, "{page:?}");
    let refused = catalog.forget(&ada, &project, &page.entries[0].id).await;
    assert!(matches!(refused, Err(MemoryError::ForgetDenied)));
    assert_eq!(catalog.forget_all(&ada, &project).await.unwrap(), 0);
}

/// A reader is in the one project their statement names, for the call it came with.
#[tokio::test]
async fn a_statement_opens_its_own_project_and_no_other() {
    let l1 = Arc::new(InProcessSiMemory::new(Plan::default().settings));
    let harness = over(l1.clone());
    let project = |id: &str| Place::Project(id.to_owned());
    let ada = Reader::new("ada");
    for id in ["p-1", "p-2"] {
        let entry = catalog_entry(Tier::Local, &format!("a problem of {id}"), 1);
        harness.attempt(&ada, &project(id), &entry, None).await;
    }
    let catalog = StoreCatalog::new().l1(l1).members(Arc::new(StatedMembers));
    let query = CatalogQuery::default();
    let owner = Reader::new("ben").member_of("p-1", ProjectRole::Owner);
    let page = catalog.list(&owner, &project("p-1"), &query).await.unwrap();
    assert_eq!(page.entries.len(), 1);
    let places = catalog.places(&owner, &[]).await.unwrap();
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].place, project("p-1"));
    for (reader, place) in [(&owner, project("p-2")), (&ada, project("p-1"))] {
        let refused = catalog.list(reader, &place, &query).await;
        assert!(matches!(refused, Err(MemoryError::PlaceNotFound)));
    }
    assert_eq!(
        catalog.forget_all(&owner, &project("p-1")).await.unwrap(),
        1
    );
}

#[tokio::test]
async fn a_catalog_over_no_store_holds_nothing() {
    let catalog = StoreCatalog::new().agent("writer");
    let ada = Reader::new("ada");
    assert!(catalog.places(&ada, &[]).await.unwrap().is_empty());
    assert_eq!(catalog.forget_all(&ada, &Place::Person).await.unwrap(), 0);
}
