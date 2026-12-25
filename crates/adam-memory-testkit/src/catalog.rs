//! The conformance suite of [`MemoryCatalog`](adam_memory::MemoryCatalog).

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    CatalogEntry, DynMemoryCatalog, InProcessCatalog, Place, ProjectRole, Reader, Source, Tier,
};
use async_trait::async_trait;

/// A catalog under test, and how a case fills it. Each case gets a fresh one.
#[async_trait]
pub trait CatalogHarness: Send + Sync {
    /// The catalog.
    fn catalog(&self) -> DynMemoryCatalog;
    /// Store `entry` in `place`, from a run `person` started. The adapter keeps the entry's id,
    /// tier, texts, `sources` and `updated`.
    async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry);
    /// Make `person` a member of `project`, or take them out with `None`.
    async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>);
}

#[async_trait]
impl CatalogHarness for InProcessCatalog {
    fn catalog(&self) -> DynMemoryCatalog {
        Arc::new(self.clone())
    }
    async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry) {
        InProcessCatalog::put(self, person, place, entry).await;
    }
    async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>) {
        InProcessCatalog::set_member(self, project, person, role).await;
    }
}

/// An entry with `id` that says `root_cause`, last changed `second` seconds after the epoch.
#[must_use]
pub fn catalog_entry(id: &str, tier: Tier, root_cause: &str, second: i64) -> CatalogEntry {
    let at = Timestamp::from_second(second).expect("a test's second is in range");
    CatalogEntry {
        id: id.to_owned(),
        tier,
        root_cause: root_cause.to_owned(),
        remedy: "do it the other way".to_owned(),
        rationale: String::new(),
        sources: Vec::new(),
        conversations: 1,
        device: None,
        created: at,
        updated: at,
        can_forget: false,
    }
}

/// The cases.
pub mod catalog_cases {
    use adam_error::{Classify, ErrorClass};
    use adam_memory::{CatalogPage, CatalogQuery, MAX_QUERY_BYTES, MemoryError};

    use super::*;

    fn ada() -> Reader {
        Reader::new("ada")
    }
    fn ben() -> Reader {
        Reader::new("ben")
    }
    fn project() -> Place {
        Place::Project("p-1".to_owned())
    }
    fn agent() -> Place {
        Place::Agent("writer".to_owned())
    }
    fn ids(page: &CatalogPage) -> Vec<&str> {
        page.entries.iter().map(|e| e.id.as_str()).collect()
    }
    async fn all(harness: &dyn CatalogHarness, reader: &Reader, place: &Place) -> CatalogPage {
        harness
            .catalog()
            .list(reader, place, &CatalogQuery::default())
            .await
            .expect("a readable place")
    }

    /// Two people with one agent have two memories, and neither deletes the other's.
    pub async fn a_persons_own_places_are_theirs_alone(harness: &dyn CatalogHarness) {
        for place in [Place::Person, agent()] {
            harness
                .put(&ada(), &place, catalog_entry("a", Tier::Shared, "ada's", 1))
                .await;
            assert_eq!(ids(&all(harness, &ada(), &place).await), ["a"]);
            assert!(all(harness, &ben(), &place).await.entries.is_empty());
            assert!(!harness.catalog().forget(&ben(), &place, "a").await.unwrap());
            assert_eq!(ids(&all(harness, &ada(), &place).await), ["a"]);
        }
    }

    /// An entry shows in its own place only.
    pub async fn an_entry_has_one_place(harness: &dyn CatalogHarness) {
        harness
            .set_member("p-1", &ada(), Some(ProjectRole::Owner))
            .await;
        harness
            .put(&ada(), &project(), catalog_entry("p", Tier::Shared, "x", 1))
            .await;
        assert_eq!(ids(&all(harness, &ada(), &project()).await), ["p"]);
        for other in [Place::Person, agent()] {
            assert!(all(harness, &ada(), &other).await.entries.is_empty());
        }
    }

    /// A project the reader is not in answers as one that does not exist, for both calls, and a
    /// member who is taken out reads nothing from the next call on.
    pub async fn a_project_is_its_members_alone(harness: &dyn CatalogHarness) {
        harness
            .set_member("p-1", &ada(), Some(ProjectRole::Owner))
            .await;
        harness
            .set_member("p-1", &ben(), Some(ProjectRole::Member))
            .await;
        harness
            .put(&ada(), &project(), catalog_entry("p", Tier::Local, "x", 1))
            .await;
        assert_eq!(ids(&all(harness, &ben(), &project()).await), ["p"]);
        harness.set_member("p-1", &ben(), None).await;
        let catalog = harness.catalog();
        let query = CatalogQuery::default();
        for place in [project(), Place::Project("no-such".to_owned())] {
            let list = catalog.list(&ben(), &place, &query).await.unwrap_err();
            let forget = catalog.forget(&ben(), &place, "p").await.unwrap_err();
            assert!(matches!(list, MemoryError::PlaceNotFound), "{list}");
            assert!(matches!(forget, MemoryError::PlaceNotFound), "{forget}");
        }
    }

    /// `can_forget` says what `forget` does, for each role, tier and author.
    pub async fn can_forget_is_what_forget_does(harness: &dyn CatalogHarness) {
        let cy = Reader::new("cy");
        for (reader, role) in [
            (ada(), ProjectRole::Owner),
            (cy, ProjectRole::Manager),
            (ben(), ProjectRole::Member),
        ] {
            harness.set_member("p-1", &reader, Some(role)).await;
            for (id, tier, author) in [
                ("own", Tier::Local, reader.clone()),
                ("other", Tier::Local, Reader::new("dee")),
                ("shared", Tier::Shared, reader.clone()),
            ] {
                harness
                    .put(&author, &project(), catalog_entry(id, tier, "x", 1))
                    .await;
                let page = all(harness, &reader, &project()).await;
                let entry = page.entries.iter().find(|e| e.id == id).expect("listed");
                assert_eq!(
                    entry.can_forget,
                    role.may_forget(tier, id == "own"),
                    "{role:?} {id}"
                );
                match harness.catalog().forget(&reader, &project(), id).await {
                    Ok(gone) => assert!(gone && entry.can_forget, "{role:?} {id}"),
                    Err(error) => {
                        assert_eq!(error.class(), ErrorClass::Rejected, "{role:?} {id}");
                        assert!(!entry.can_forget, "{role:?} {id}");
                        let left = all(harness, &reader, &project()).await;
                        assert!(ids(&left).contains(&id), "a refusal deletes nothing");
                    }
                }
            }
        }
    }

    /// A forgotten entry is gone, its neighbour is not, and a second forget is `false`.
    pub async fn forget_deletes_one_entry_once(harness: &dyn CatalogHarness) {
        for (id, second) in [("a", 1), ("b", 2)] {
            harness
                .put(&ada(), &agent(), catalog_entry(id, Tier::Local, id, second))
                .await;
        }
        let catalog = harness.catalog();
        assert!(catalog.forget(&ada(), &agent(), "a").await.unwrap());
        assert!(!catalog.forget(&ada(), &agent(), "a").await.unwrap());
        assert_eq!(ids(&all(harness, &ada(), &agent()).await), ["b"]);
    }

    /// The last changed comes first, and pages neither repeat nor skip an entry, also when two
    /// changed at once and when the last entry of a page is deleted before the next is read.
    pub async fn pages_are_newest_first_and_whole(harness: &dyn CatalogHarness) {
        for (id, second) in [("a", 1), ("b", 3), ("c", 2), ("d", 2), ("e", 0)] {
            harness
                .put(&ada(), &agent(), catalog_entry(id, Tier::Local, id, second))
                .await;
        }
        let catalog = harness.catalog();
        let mut query = CatalogQuery {
            limit: Some(2),
            ..CatalogQuery::default()
        };
        let mut seen = Vec::new();
        loop {
            let page = catalog.list(&ada(), &agent(), &query).await.unwrap();
            assert!(page.entries.len() <= 2);
            seen.extend(ids(&page).into_iter().map(str::to_owned));
            let last = seen.last().expect("a page before the last holds entries");
            assert!(catalog.forget(&ada(), &agent(), last).await.unwrap());
            match page.next {
                Some(next) => query.cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(seen, ["b", "c", "d", "a", "e"]);
    }

    /// The tier and the search narrow the list, and the search ignores case.
    pub async fn a_query_narrows_the_list(harness: &dyn CatalogHarness) {
        for (id, tier, text) in [
            ("a", Tier::Local, "The Customs form"),
            ("b", Tier::Shared, "customs at night"),
            ("c", Tier::Shared, "the lockfile"),
        ] {
            harness
                .put(&ada(), &agent(), catalog_entry(id, tier, text, 1))
                .await;
        }
        let list = |tier, search: Option<&str>| CatalogQuery {
            tier,
            search: search.map(str::to_owned),
            ..CatalogQuery::default()
        };
        let catalog = harness.catalog();
        for (query, expected) in [
            (list(Some(Tier::Shared), None), vec!["b", "c"]),
            (list(None, Some("CUSTOMS")), vec!["a", "b"]),
            (list(Some(Tier::Local), Some("customs")), vec!["a"]),
            (list(None, Some("nothing like it")), vec![]),
        ] {
            let page = catalog.list(&ada(), &agent(), &query).await.unwrap();
            assert_eq!(ids(&page), expected, "{query:?}");
        }
    }

    /// A conversation narrows the list to what came from it, whoever else taught the same.
    pub async fn a_conversation_narrows_the_list(harness: &dyn CatalogHarness) {
        for (id, conversations) in [("a", vec!["c-1"]), ("b", vec!["c-2", "c-1"]), ("c", vec![])] {
            let mut entry = catalog_entry(id, Tier::Local, id, 1);
            entry.sources = conversations
                .into_iter()
                .map(|conversation| Source {
                    conversation: conversation.to_owned(),
                    agent: "writer".to_owned(),
                    at: entry.updated,
                })
                .collect();
            harness.put(&ada(), &agent(), entry).await;
        }
        for (conversation, expected) in
            [("c-1", vec!["a", "b"]), ("c-2", vec!["b"]), ("c-3", vec![])]
        {
            let query = CatalogQuery {
                conversation: Some(conversation.to_owned()),
                ..CatalogQuery::default()
            };
            let page = harness
                .catalog()
                .list(&ada(), &agent(), &query)
                .await
                .unwrap();
            assert_eq!(ids(&page), expected, "{conversation}");
        }
    }

    /// A blank reader, a blank or long id, a long search and a foreign cursor are refused.
    pub async fn a_bad_request_is_refused(harness: &dyn CatalogHarness) {
        let catalog = harness.catalog();
        let long = "x".repeat(MAX_QUERY_BYTES + 1);
        let query = CatalogQuery::default();
        let searching = CatalogQuery {
            search: Some(long.clone()),
            ..CatalogQuery::default()
        };
        let foreign = CatalogQuery {
            cursor: Some("not ours".to_owned()),
            ..CatalogQuery::default()
        };
        for (reader, place, query) in [
            (Reader::new(" "), Place::Person, &query),
            (ada(), Place::Agent(String::new()), &query),
            (ada(), Place::Project(long.clone()), &query),
            (ada(), Place::Person, &searching),
            (ada(), Place::Person, &foreign),
        ] {
            let error = catalog.list(&reader, &place, query).await.unwrap_err();
            assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
        }
        for (reader, id) in [(Reader::new(" "), "a"), (ada(), long.as_str())] {
            let error = catalog
                .forget(&reader, &Place::Person, id)
                .await
                .unwrap_err();
            assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
        }
    }
}

/// Writes the catalog cases into a module of the implementing crate.
///
/// `$make` is a path to an `async fn() -> impl CatalogHarness`, called once per case; each call
/// answers an empty catalog. A second path, to a `fn() -> bool`, skips every case when it is
/// `false`.
#[macro_export]
macro_rules! catalog_conformance {
    ($make:path $(, $available:path)?) => {
        $crate::catalog_conformance!(@cases $make, ($($available)?),
            a_persons_own_places_are_theirs_alone,
            an_entry_has_one_place,
            a_project_is_its_members_alone,
            can_forget_is_what_forget_does,
            forget_deletes_one_entry_once,
            pages_are_newest_first_and_whole,
            a_query_narrows_the_list,
            a_conversation_narrows_the_list,
            a_bad_request_is_refused,
        );
    };
    (@cases $make:path, $available:tt, $($case:ident,)+) => {
        #[allow(missing_docs)]
        mod catalog_conformance {
            $(
                #[::tokio::test(flavor = "multi_thread")]
                async fn $case() {
                    $crate::catalog_conformance!(@skip $available);
                    $crate::catalog_cases::$case(&$make().await).await;
                }
            )+
        }
    };
    (@skip ()) => {};
    (@skip ($available:path)) => { if !$available() { return; } };
}
