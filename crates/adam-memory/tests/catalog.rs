//! The catalog suite against the in-process reference, and against a catalog that gets the person
//! wrong, which the suite must reject.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_memory::{
    CatalogEntry, CatalogPage, CatalogQuery, DynMemoryCatalog, InProcessCatalog, MemoryCatalog,
    MemoryResult, Place, ProjectRole, Reader,
};
use adam_memory_testkit::{CatalogHarness, catalog_cases};
use async_trait::async_trait;

async fn make() -> InProcessCatalog {
    InProcessCatalog::new()
}

adam_memory_testkit::catalog_conformance!(crate::make);

/// Answers every person as one: what an agent does when it takes the server that calls it for the
/// person who asks.
#[derive(Clone, Default)]
struct PersonBlind(InProcessCatalog);

fn everyone() -> Reader {
    Reader::new("the calling server")
}

#[async_trait]
impl MemoryCatalog for PersonBlind {
    async fn list(
        &self,
        _: &Reader,
        place: &Place,
        query: &CatalogQuery,
    ) -> MemoryResult<CatalogPage> {
        self.0.list(&everyone(), place, query).await
    }
    async fn forget(&self, _: &Reader, place: &Place, id: &str) -> MemoryResult<bool> {
        self.0.forget(&everyone(), place, id).await
    }
}

#[async_trait]
impl CatalogHarness for PersonBlind {
    fn catalog(&self) -> DynMemoryCatalog {
        Arc::new(self.clone())
    }
    async fn put(&self, _: &Reader, place: &Place, entry: CatalogEntry) {
        self.0.put(&everyone(), place, entry).await;
    }
    async fn set_member(&self, project: &str, _: &Reader, role: Option<ProjectRole>) {
        self.0.set_member(project, &everyone(), role).await;
    }
}

#[tokio::test]
#[should_panic(expected = "is_empty")]
async fn a_catalog_that_mixes_people_is_rejected() {
    catalog_cases::a_persons_own_places_are_theirs_alone(&PersonBlind::default()).await;
}
