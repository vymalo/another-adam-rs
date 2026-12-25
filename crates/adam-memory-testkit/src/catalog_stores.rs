//! The [`CatalogHarness`] of [`StoreCatalog`]: it fills the stores the way runs and the promotion
//! pass do, so the catalog suite proves a real L1, L2 and evidence store together.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use adam_core::{RunId, Timestamp};
use adam_memory::{
    AttemptDraft, AttemptId, CatalogEntry, DynEvidence, DynEvidenceScopes, DynMemory,
    DynMemoryCatalog, DynMemoryScopes, DynSiMemory, EvidenceDraft, EvidenceScopes, EvidenceSource,
    LessonDraft, LessonProvenance, MemoryResult, MemoryScope, MemoryScopes, Place, ProjectMembers,
    ProjectName, ProjectRole, PromotionId, Provenance, Reader, Scope, StoreCatalog, Tier,
};
use async_trait::async_trait;
use tokio::sync::RwLock;

use crate::CatalogHarness;

/// The members of the projects of a test.
#[derive(Default)]
struct Members(RwLock<BTreeMap<(String, String), ProjectRole>>);

#[async_trait]
impl ProjectMembers for Members {
    async fn role(&self, reader: &Reader, project: &str) -> MemoryResult<Option<ProjectRole>> {
        let key = (reader.as_str().to_owned(), project.to_owned());
        Ok(self.0.read().await.get(&key).copied())
    }
    async fn projects(&self, reader: &Reader) -> MemoryResult<Vec<ProjectName>> {
        let members = self.0.read().await;
        Ok(members
            .keys()
            .filter(|(person, _)| person == reader.as_str())
            .map(|(_, id)| ProjectName {
                id: id.clone(),
                name: Some(format!("the project {id}")),
            })
            .collect())
    }
}

/// Opens each scope of a store under a name of this harness's own, so two cases over one database
/// never meet, and neither do two runs of the suite.
struct Salted<T> {
    salt: RunId,
    store: T,
}

impl<T> Salted<T> {
    fn scope(&self, scope: &MemoryScope) -> MemoryScope {
        MemoryScope::new(format!("{} {scope}", self.salt))
    }
}

impl<T: MemoryScopes> MemoryScopes for Salted<T> {
    fn open(&self, scope: &MemoryScope) -> DynMemory {
        self.store.open(&self.scope(scope))
    }
}

impl<T: EvidenceScopes> EvidenceScopes for Salted<T> {
    fn open(&self, scope: &MemoryScope) -> DynEvidence {
        self.store.open(&self.scope(scope))
    }
}

/// A [`StoreCatalog`] over the given stores.
pub struct StoreHarness {
    l1: DynSiMemory,
    lessons: DynMemoryScopes,
    evidence: DynEvidenceScopes,
    members: Arc<Members>,
    /// What must outlive the case.
    guard: Option<Box<dyn std::any::Any + Send + Sync>>,
}

/// What a stored conversation id starts with, as the host of a real one adds its caller's name.
const HOST: &str = "host:";

impl StoreHarness {
    /// A harness over an empty L1, and over an L2 whose scopes it opens under names of its own.
    #[must_use]
    pub fn new(l1: DynSiMemory, lessons: impl MemoryScopes, evidence: impl EvidenceScopes) -> Self {
        let salt = RunId::new();
        Self {
            l1,
            lessons: Arc::new(Salted {
                salt,
                store: lessons,
            }),
            evidence: Arc::new(Salted {
                salt,
                store: evidence,
            }),
            members: Arc::default(),
            guard: None,
        }
    }

    /// Keep `guard` for as long as the harness, such as the directory of its L1.
    #[must_use]
    pub fn holding(mut self, guard: impl std::any::Any + Send + Sync) -> Self {
        self.guard = Some(Box::new(guard));
        self
    }

    /// The L1 it fills.
    #[must_use]
    pub fn l1(&self) -> &DynSiMemory {
        &self.l1
    }

    /// The lessons and the evidence of `reader`'s `place`.
    #[must_use]
    pub fn l2(&self, reader: &Reader, place: &Place) -> (DynMemory, DynEvidence) {
        let scope = Scope::of(reader, place).memory_scope();
        let scope = scope.expect("a verified person's place has an L2 scope");
        (self.lessons.open(&scope), self.evidence.open(&scope))
    }

    /// One observed attempt of a run of `person` in `conversation`, or in none.
    pub async fn attempt(
        &self,
        person: &Reader,
        place: &Place,
        entry: &CatalogEntry,
        conversation: Option<&str>,
    ) {
        let conversation = conversation.map(|id| format!("{HOST}{id}"));
        let run = RunId::new();
        let mut from = Provenance::new(run, conversation.as_deref().unwrap_or(Provenance::UNNAMED));
        // As `si_record` does: only a scope that several people and agents share says whose it was.
        if let Place::Project(_) = place {
            from = from.person(person.as_str()).agent("writer");
        }
        let id = AttemptId::for_call(run, "call_0");
        let draft = AttemptDraft::new(&entry.root_cause, id.clone(), from).remedy(&entry.remedy);
        let scope = Scope::of(person, place);
        self.l1.record(&scope, draft).await.expect("an attempt");
        let worked = adam_memory::Observation::new(adam_memory::Outcome::Success, "it worked");
        self.l1
            .observe(&scope, &id, worked)
            .await
            .expect("an outcome");
    }
}

#[async_trait]
impl CatalogHarness for StoreHarness {
    fn catalog(&self) -> DynMemoryCatalog {
        Arc::new(
            StoreCatalog::new()
                .l1(self.l1.clone())
                .l2(self.lessons.clone(), self.evidence.clone())
                .members(self.members.clone())
                .open_as(|id| id.strip_prefix(HOST).map(str::to_owned)),
        )
    }

    async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry) -> String {
        // The stores stamp the time themselves, to the microsecond: two writes must not share one.
        tokio::time::sleep(Duration::from_millis(2)).await;
        let audience = Scope::of(person, place).audience();
        let mut named = entry.sources.iter().map(|source| &source.conversation);
        let first = named.next();
        self.attempt(person, place, &entry, first.map(String::as_str))
            .await;
        if entry.tier == Tier::Shared {
            // The other chats are known from the evidence alone, as when L1 is on another machine.
            let sources: Vec<EvidenceSource> = named
                .map(|id| EvidenceSource::new(format!("{HOST}{id}"), agent(place), entry.updated))
                .collect();
            let (lessons, evidence) = self.l2(person, place);
            let now = Timestamp::now();
            let draft = EvidenceDraft::new(audience.clone(), "l1:a", &entry.root_cause, now, now)
                .remedy(&entry.remedy)
                .counts(3, 0, 3, 3)
                .sources(sources);
            evidence.submit(draft).await.expect("the evidence");
            let from = LessonProvenance::new(["l1:a"], "reviewer");
            let draft = LessonDraft::new(audience.clone(), &entry.root_cause, from)
                .remedy(&entry.remedy)
                .rationale(&entry.rationale);
            lessons.record(draft).await.expect("the lesson");
        }
        PromotionId::of(&entry.root_cause, &audience)
            .as_str()
            .to_owned()
    }

    async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>) {
        let key = (person.as_str().to_owned(), project.to_owned());
        let mut members = self.members.0.write().await;
        match role {
            Some(role) => members.insert(key, role),
            None => members.remove(&key),
        };
    }
}

fn agent(place: &Place) -> Option<String> {
    matches!(place, Place::Project(_)).then(|| "writer".to_owned())
}

/// What only real stores can show.
pub mod store_catalog_cases {
    use adam_core::Timestamp;
    use adam_memory::{
        Audience, BuiltinPass, CatalogQuery, PassInput, PromotionPass as _, PromotionPolicy, Scope,
        Sources, Tier,
    };

    use super::*;
    use crate::{ApproveAll, catalog_entry};

    /// Three chats teach one problem, a pass makes a lesson of it, and a forget by the person
    /// removes the lesson, its evidence and the L1 problem together. The next pass, also over the
    /// same evidence sent again, makes nothing.
    ///
    /// # Panics
    ///
    /// When a part stays, the lesson comes back, or its chats are not named.
    pub async fn a_forgotten_lesson_leaves_nothing_and_stays_gone(harness: &StoreHarness) {
        let (ada, writer) = (Reader::new("ada"), Place::Agent("writer".to_owned()));
        let audience = Audience::new("writer");
        let entry = catalog_entry(Tier::Local, "the form was refused", 1);
        for chat in ["c-1", "c-2", "c-3"] {
            for _ in 0..4 {
                harness.attempt(&ada, &writer, &entry, Some(chat)).await;
            }
        }
        let (lessons, evidence) = harness.l2(&ada, &writer);
        let pass = BuiltinPass::new(
            harness.l1().clone(),
            Scope::of(&ada, &writer),
            "l1:a",
            evidence.clone(),
            lessons.clone(),
            Arc::new(ApproveAll::default()),
        );
        let run = async || {
            let policy = PromotionPolicy::default().sources(Sources::Conversations);
            let input = PassInput::new(audience.clone(), Timestamp::now()).policy(policy);
            pass.run(&input).await.expect("a pass")
        };
        assert_eq!(run().await.promoted.len(), 1, "three chats are enough");

        // One entry, with its chats, also when the L1 that saw them holds them no more.
        let catalog = harness.catalog();
        let query = CatalogQuery::default();
        let kept = evidence.gather(Timestamp::UNIX_EPOCH).await.expect("kept");
        for swept in [false, true] {
            if swept {
                let scope = Scope::of(&ada, &writer);
                harness
                    .l1()
                    .sweep(&scope, Timestamp::now())
                    .await
                    .expect("a sweep");
            }
            let page = catalog.list(&ada, &writer, &query).await.expect("a page");
            assert_eq!(page.entries.len(), 1, "{page:?}");
            let shown = &page.entries[0];
            assert_eq!((shown.tier, shown.conversations), (Tier::Shared, 3));
            let mut chats: Vec<_> = shown.sources.iter().map(|s| &s.conversation).collect();
            chats.sort();
            assert_eq!(chats, ["c-1", "c-2", "c-3"]);
        }
        // What L1 learned again after the sweep goes too.
        harness.attempt(&ada, &writer, &entry, Some("c-4")).await;
        let page = catalog.list(&ada, &writer, &query).await.expect("a page");
        let id = &page.entries[0].id;
        assert!(catalog.forget(&ada, &writer, id).await.expect("a forget"));

        let scope = Scope::of(&ada, &writer);
        let l1 = harness.l1().recall(&scope).await.expect("L1");
        assert!(l1.is_empty(), "the L1 problem stayed: {l1:?}");
        let left = lessons.recall(&audience).await.expect("L2");
        assert!(left.is_empty(), "the lesson stayed: {left:?}");
        let left = evidence.gather(Timestamp::UNIX_EPOCH).await.expect("L2");
        assert!(left.is_empty(), "the evidence stayed: {left:?}");

        for record in kept {
            let draft = EvidenceDraft::new(
                record.audience,
                record.l1_scope,
                record.root_cause,
                record.first_observed,
                record.last_observed,
            )
            .remedy(record.remedy)
            .counts(
                record.successes,
                record.failures,
                record.runs,
                record.conversations,
            );
            evidence.submit(draft).await.expect("accepted and dropped");
        }
        assert!(run().await.promoted.is_empty(), "the lesson came back");
        let page = catalog.list(&ada, &writer, &query).await.expect("a page");
        assert!(page.entries.is_empty(), "{page:?}");
    }

    /// `forget_all` also takes the evidence of a problem that never became a lesson, which no list
    /// shows, and does not count it.
    ///
    /// # Panics
    ///
    /// When the evidence stays or is counted.
    pub async fn forget_all_takes_what_no_list_shows(harness: &StoreHarness) {
        let (ada, writer) = (Reader::new("ada"), Place::Agent("writer".to_owned()));
        let (_, evidence) = harness.l2(&ada, &writer);
        let now = Timestamp::now();
        let audience = Audience::new("writer");
        let draft = EvidenceDraft::new(audience, "l1:b", "seen elsewhere", now, now)
            .remedy("a remedy")
            .counts(1, 0, 1, 1);
        evidence.submit(draft).await.expect("the evidence");
        let catalog = harness.catalog();
        let query = CatalogQuery::default();
        let page = catalog.list(&ada, &writer, &query).await.expect("a page");
        assert!(page.entries.is_empty(), "{page:?}");
        assert_eq!(catalog.forget_all(&ada, &writer).await.expect("all"), 0);
        let left = evidence.gather(Timestamp::UNIX_EPOCH).await.expect("L2");
        assert!(left.is_empty(), "{left:?}");
    }
}

/// Writes the catalog suite and the store cases into the calling crate, for a [`StoreHarness`].
///
/// `$make` is a path to an `async fn() -> StoreHarness`, called once per case, each time with an
/// empty L1. A second path, to a `fn() -> bool`, skips every case when
/// it is `false`.
#[macro_export]
macro_rules! store_catalog_conformance {
    ($make:path $(, $available:path)?) => {
        $crate::catalog_conformance!($make $(, $available)?);

        #[allow(missing_docs)]
        mod store_catalog_conformance {
            #[::tokio::test(flavor = "multi_thread")]
            async fn a_forgotten_lesson_leaves_nothing_and_stays_gone() {
                $(if !$available() { return; })?
                $crate::store_catalog_cases::a_forgotten_lesson_leaves_nothing_and_stays_gone(
                    &$make().await,
                )
                .await;
            }

            #[::tokio::test(flavor = "multi_thread")]
            async fn forget_all_takes_what_no_list_shows() {
                $(if !$available() { return; })?
                $crate::store_catalog_cases::forget_all_takes_what_no_list_shows(&$make().await)
                    .await;
            }
        }
    };
}
