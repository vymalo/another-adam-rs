//! The catalog suite against [`StoreCatalog`] over the in-process stores and over a folder. The
//! database adapters run the same suite.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_memory::{
    DynSiMemory, FolderSiMemory, InProcessEvidence, InProcessMemory, InProcessSiMemory,
    MemoryCatalog as _, Place, Reader, StoreCatalog,
};
use adam_memory_testkit::{EvidencePlan, LessonPlan, Plan, StoreHarness, memory_scope};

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

#[tokio::test]
async fn a_catalog_over_no_store_holds_nothing() {
    let catalog = StoreCatalog::new().agent("writer");
    let ada = Reader::new("ada");
    assert!(catalog.places(&ada, &[]).await.unwrap().is_empty());
    assert_eq!(catalog.forget_all(&ada, &Place::Person).await.unwrap(), 0);
}
