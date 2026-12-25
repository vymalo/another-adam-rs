//! The catalog suite against the in-process reference, and against a catalog that gets the person
//! wrong, which the suite must reject.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_memory::{
    CatalogEntry, CatalogPage, CatalogQuery, DynMemoryCatalog, InProcessCatalog, MemoryCatalog,
    MemoryResult, Place, PlaceSummary, ProjectRole, Reader, SeenDevice, Tier,
};
use adam_memory_testkit::{CatalogHarness, catalog_cases, catalog_entry};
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
    async fn places(&self, _: &Reader, agents: &[String]) -> MemoryResult<Vec<PlaceSummary>> {
        self.0.places(&everyone(), agents).await
    }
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
    async fn forget_all(&self, _: &Reader, place: &Place) -> MemoryResult<u64> {
        self.0.forget_all(&everyone(), place).await
    }
}

#[async_trait]
impl CatalogHarness for PersonBlind {
    fn catalog(&self) -> DynMemoryCatalog {
        Arc::new(self.clone())
    }
    async fn put(&self, _: &Reader, place: &Place, entry: CatalogEntry) -> String {
        CatalogHarness::put(&self.0, &everyone(), place, entry).await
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

#[tokio::test]
async fn the_fake_names_a_place_and_the_readers_own_devices() {
    let catalog = InProcessCatalog::new();
    let (ada, ben) = (Reader::new("ada"), Reader::new("ben"));
    let project = Place::Project("p-1".to_owned());
    let entry = catalog_entry(Tier::Local, "a", 7);
    let devices = vec![SeenDevice {
        device: "d-1".to_owned(),
        seen_at: entry.updated,
    }];
    for person in [&ada, &ben] {
        catalog
            .set_member("p-1", person, Some(ProjectRole::Member))
            .await;
    }
    catalog.put(&ada, &project, entry).await;
    catalog.set_name(project.clone(), "The move").await;
    catalog.set_devices(&ada, &project, devices.clone()).await;
    let places = catalog.places(&ben, &[]).await.unwrap();
    assert_eq!(
        serde_json::to_value(&places).unwrap(),
        serde_json::json!([
            {"place": {"kind": "project", "id": "p-1"}, "name": "The move", "count": 1}
        ])
    );
    let query = CatalogQuery::default();
    for (reader, expected) in [(&ada, devices), (&ben, vec![])] {
        let page = catalog.list(reader, &project, &query).await.unwrap();
        assert_eq!(page.devices, expected);
    }
}
