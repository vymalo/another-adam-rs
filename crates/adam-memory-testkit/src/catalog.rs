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
    /// Store `entry` in `place`, from a run `person` started, and return the id the catalog gives
    /// it. The adapter keeps the entry's tier, texts and `sources`. It may give an id and a time of
    /// its own: the cases store the oldest first.
    async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry) -> String;
    /// Make `person` a member of `project`, or take them out with `None`.
    async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>);
}

#[async_trait]
impl CatalogHarness for InProcessCatalog {
    fn catalog(&self) -> DynMemoryCatalog {
        Arc::new(self.clone())
    }
    async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry) -> String {
        let id = entry.id.clone();
        InProcessCatalog::put(self, person, place, entry).await;
        id
    }
    async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>) {
        InProcessCatalog::set_member(self, project, person, role).await;
    }
}

/// An entry that says `root_cause`, last changed `second` seconds after the epoch.
#[must_use]
pub fn catalog_entry(tier: Tier, root_cause: &str, second: i64) -> CatalogEntry {
    let at = Timestamp::from_second(second).expect("a test's second is in range");
    CatalogEntry {
        id: format!("id of {root_cause}"),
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
    use adam_memory::{
        CatalogPage, CatalogQuery, MAX_AGENTS, MAX_QUERY_BYTES, MemoryError, PlaceSummary,
    };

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
    fn causes(page: &CatalogPage) -> Vec<&str> {
        page.entries.iter().map(|e| e.root_cause.as_str()).collect()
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
        let catalog = harness.catalog();
        for place in [Place::Person, agent()] {
            let id = harness
                .put(&ada(), &place, catalog_entry(Tier::Shared, "ada's", 1))
                .await;
            assert_eq!(causes(&all(harness, &ada(), &place).await), ["ada's"]);
            assert!(all(harness, &ben(), &place).await.entries.is_empty());
            assert!(!catalog.forget(&ben(), &place, &id).await.unwrap());
            assert_eq!(catalog.forget_all(&ben(), &place).await.unwrap(), 0);
            assert_eq!(causes(&all(harness, &ada(), &place).await), ["ada's"]);
        }
    }

    /// An entry shows in its own place only.
    pub async fn an_entry_has_one_place(harness: &dyn CatalogHarness) {
        harness
            .set_member("p-1", &ada(), Some(ProjectRole::Owner))
            .await;
        harness
            .put(&ada(), &project(), catalog_entry(Tier::Shared, "x", 1))
            .await;
        assert_eq!(causes(&all(harness, &ada(), &project()).await), ["x"]);
        for other in [Place::Person, agent()] {
            assert!(all(harness, &ada(), &other).await.entries.is_empty());
        }
    }

    /// A project the reader is not in answers as one that does not exist, for every call, and a
    /// member who is taken out reads nothing from the next call on.
    pub async fn a_project_is_its_members_alone(harness: &dyn CatalogHarness) {
        for (person, role) in [(ada(), ProjectRole::Owner), (ben(), ProjectRole::Member)] {
            harness.set_member("p-1", &person, Some(role)).await;
        }
        let id = harness
            .put(&ada(), &project(), catalog_entry(Tier::Local, "x", 1))
            .await;
        assert_eq!(causes(&all(harness, &ben(), &project()).await), ["x"]);
        harness.set_member("p-1", &ben(), None).await;
        let catalog = harness.catalog();
        let query = CatalogQuery::default();
        for place in [project(), Place::Project("no-such".to_owned())] {
            for error in [
                catalog.list(&ben(), &place, &query).await.unwrap_err(),
                catalog.forget(&ben(), &place, &id).await.unwrap_err(),
                catalog.forget_all(&ben(), &place).await.unwrap_err(),
            ] {
                assert!(matches!(error, MemoryError::PlaceNotFound), "{error}");
            }
        }
        assert!(catalog.places(&ben(), &[]).await.unwrap().is_empty());
        assert_eq!(causes(&all(harness, &ada(), &project()).await), ["x"]);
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
            for (kind, tier, author) in [
                ("own", Tier::Local, reader.clone()),
                ("other", Tier::Local, Reader::new("dee")),
                ("shared", Tier::Shared, reader.clone()),
            ] {
                let cause = format!("{} {kind}", reader.as_str());
                let id = harness
                    .put(&author, &project(), catalog_entry(tier, &cause, 1))
                    .await;
                let page = all(harness, &reader, &project()).await;
                let entry = page.entries.iter().find(|e| e.id == id).expect("listed");
                assert_eq!((&entry.root_cause, entry.tier), (&cause, tier));
                assert_eq!(
                    entry.can_forget,
                    role.may_forget(tier, kind == "own"),
                    "{cause}"
                );
                match harness.catalog().forget(&reader, &project(), &id).await {
                    Ok(gone) => assert!(gone && entry.can_forget, "{cause}"),
                    Err(error) => {
                        assert_eq!(error.class(), ErrorClass::Rejected, "{cause}");
                        assert!(!entry.can_forget, "{cause}");
                        let left = all(harness, &reader, &project()).await;
                        assert!(causes(&left).contains(&cause.as_str()), "it stays");
                    }
                }
            }
        }
    }

    /// A forgotten entry is gone, its neighbour is not, and a second forget is `false`.
    pub async fn forget_deletes_one_entry_once(harness: &dyn CatalogHarness) {
        let mut ids = Vec::new();
        for (cause, tier) in [("a", Tier::Shared), ("b", Tier::Local), ("c", Tier::Local)] {
            ids.push(
                harness
                    .put(&ada(), &agent(), catalog_entry(tier, cause, 1))
                    .await,
            );
        }
        let catalog = harness.catalog();
        for id in &ids[..2] {
            assert!(catalog.forget(&ada(), &agent(), id).await.unwrap());
            assert!(!catalog.forget(&ada(), &agent(), id).await.unwrap());
        }
        assert_eq!(causes(&all(harness, &ada(), &agent()).await), ["c"]);
    }

    /// `forget_all` empties one place and touches no other. In a project a member takes only what
    /// they may delete, and the number says what went.
    pub async fn forget_all_empties_one_place(harness: &dyn CatalogHarness) {
        for (person, role) in [(ada(), ProjectRole::Owner), (ben(), ProjectRole::Member)] {
            harness.set_member("p-1", &person, Some(role)).await;
        }
        for place in [project(), agent(), Place::Person] {
            for (person, tier, cause) in [
                (ada(), Tier::Shared, "ada's lesson"),
                (ada(), Tier::Local, "ada's own"),
                (ben(), Tier::Local, "ben's own"),
            ] {
                harness
                    .put(&person, &place, catalog_entry(tier, cause, 1))
                    .await;
            }
        }
        let catalog = harness.catalog();
        assert_eq!(catalog.forget_all(&ben(), &project()).await.unwrap(), 1);
        let left = all(harness, &ada(), &project()).await;
        assert_eq!(left.entries.len(), 2, "{left:?}");
        assert!(!causes(&left).contains(&"ben's own"));
        assert_eq!(catalog.forget_all(&ada(), &project()).await.unwrap(), 2);
        assert_eq!(catalog.forget_all(&ada(), &agent()).await.unwrap(), 2);
        assert_eq!(catalog.forget_all(&ada(), &agent()).await.unwrap(), 0);
        for (reader, place, held) in [
            (ada(), project(), 0),
            (ada(), agent(), 0),
            (ben(), agent(), 1),
            (ada(), Place::Person, 2),
        ] {
            let left = all(harness, &reader, &place).await;
            assert_eq!(left.entries.len(), held, "{reader:?} {place:?}");
        }
    }

    /// `places` names each place that holds something the reader may read, with how much, and no
    /// place of anybody else's, also when the reader asks about its agent.
    pub async fn places_are_what_the_reader_may_read(harness: &dyn CatalogHarness) {
        harness
            .set_member("p-1", &ada(), Some(ProjectRole::Owner))
            .await;
        harness
            .set_member("p-2", &ben(), Some(ProjectRole::Owner))
            .await;
        let other_project = Place::Project("p-2".to_owned());
        let other_agent = Place::Agent("painter".to_owned());
        for (person, place, cause) in [
            (ada(), Place::Person, "a"),
            (ada(), agent(), "b"),
            (ada(), agent(), "c"),
            (ada(), project(), "d"),
            (ben(), other_project, "e"),
            (ben(), other_agent.clone(), "f"),
        ] {
            for tier in [Tier::Local, Tier::Shared] {
                let cause = format!("{cause} {tier:?}");
                harness
                    .put(&person, &place, catalog_entry(tier, &cause, 1))
                    .await;
            }
        }
        let asked = ["writer", "painter", "nobody"].map(str::to_owned);
        for (reader, expected) in [
            (
                ada(),
                vec![(Place::Person, 2), (project(), 2), (agent(), 4)],
            ),
            (Reader::new("dee"), vec![]),
        ] {
            let places = harness.catalog().places(&reader, &asked).await.unwrap();
            let found: Vec<(Place, u64)> = places
                .into_iter()
                .map(|PlaceSummary { place, count, .. }| (place, count))
                .collect();
            assert_eq!(found, expected, "{reader:?}");
        }
        let catalog = harness.catalog();
        catalog.forget_all(&ben(), &other_agent).await.unwrap();
        let left = catalog.places(&ben(), &asked).await.unwrap();
        assert_eq!(left.len(), 1, "an emptied place is left out: {left:?}");
    }

    /// The last changed comes first, and pages neither repeat nor skip an entry, also when the last
    /// entry of a page is deleted before the next is read.
    pub async fn pages_are_newest_first_and_whole(harness: &dyn CatalogHarness) {
        for (cause, second) in [("e", 0), ("a", 1), ("c", 2), ("d", 2), ("b", 3)] {
            harness
                .put(&ada(), &agent(), catalog_entry(Tier::Local, cause, second))
                .await;
        }
        let whole = all(harness, &ada(), &agent()).await;
        let mut sorted = whole.entries.clone();
        // Two entries may have changed at once: the id decides then.
        sorted.sort_by(|a, b| (b.updated, &a.id).cmp(&(a.updated, &b.id)));
        assert_eq!(whole.entries, sorted);
        let whole = causes(&whole);
        assert_eq!((whole[0], &whole[3..]), ("b", ["a", "e"].as_slice()));
        let catalog = harness.catalog();
        let mut query = CatalogQuery {
            limit: Some(2),
            ..CatalogQuery::default()
        };
        let mut seen = Vec::new();
        loop {
            let page = catalog.list(&ada(), &agent(), &query).await.unwrap();
            assert!(page.entries.len() <= 2);
            seen.extend(causes(&page).into_iter().map(str::to_owned));
            let last = page.entries.last().expect("a page is not empty");
            assert!(catalog.forget(&ada(), &agent(), &last.id).await.unwrap());
            match page.next {
                Some(next) => query.cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(seen, whole);
    }

    /// The tier and the search narrow the list, and the search ignores case.
    pub async fn a_query_narrows_the_list(harness: &dyn CatalogHarness) {
        let (form, night, lock) = ("The Customs form", "customs at night", "the lockfile");
        for (tier, text, second) in [
            (Tier::Shared, lock, 1),
            (Tier::Shared, night, 2),
            (Tier::Local, form, 3),
        ] {
            harness
                .put(&ada(), &agent(), catalog_entry(tier, text, second))
                .await;
        }
        let list = |tier, search: Option<&str>| CatalogQuery {
            tier,
            search: search.map(str::to_owned),
            ..CatalogQuery::default()
        };
        let catalog = harness.catalog();
        for (query, expected) in [
            (list(Some(Tier::Shared), None), vec![night, lock]),
            (list(None, Some("CUSTOMS")), vec![form, night]),
            (list(Some(Tier::Local), Some("customs")), vec![form]),
            (list(None, Some("nothing like it")), vec![]),
        ] {
            let page = catalog.list(&ada(), &agent(), &query).await.unwrap();
            assert_eq!(causes(&page), expected, "{query:?}");
        }
    }

    /// An entry names the conversations it came from, once each, in both tiers, and a conversation
    /// narrows the list to what came from it, whoever else taught the same.
    pub async fn a_conversation_narrows_the_list(harness: &dyn CatalogHarness) {
        for (tier, cause, conversations) in [
            (Tier::Local, "c", vec!["c-4"]),
            (Tier::Shared, "b", vec!["c-1", "c-2"]),
            (Tier::Local, "a", vec!["c-1"]),
        ] {
            let mut entry = catalog_entry(tier, cause, 1);
            entry.sources = conversations
                .iter()
                .map(|conversation| Source {
                    conversation: (*conversation).to_owned(),
                    agent: "writer".to_owned(),
                    at: entry.updated,
                })
                .collect();
            harness.put(&ada(), &agent(), entry).await;
            let page = all(harness, &ada(), &agent()).await;
            let listed = page.entries.iter().find(|e| e.root_cause == cause);
            let sources = &listed.expect("listed").sources;
            let mut named: Vec<&str> = sources.iter().map(|s| s.conversation.as_str()).collect();
            named.sort_unstable();
            assert_eq!(named, conversations, "{cause}");
            assert!(sources.iter().all(|source| source.agent == "writer"));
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
            let mut found = causes(&page);
            found.sort_unstable();
            assert_eq!(found, expected, "{conversation}");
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
        for agents in [
            vec![String::new()],
            vec![long.clone()],
            vec!["writer".to_owned(); MAX_AGENTS + 1],
        ] {
            let error = catalog.places(&ada(), &agents).await.unwrap_err();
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
            forget_all_empties_one_place,
            places_are_what_the_reader_may_read,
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
