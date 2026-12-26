//! [`StoreCatalog`]: the [`MemoryCatalog`] over the stores the agents really write, L1 and L2.
//!
//! One problem is one entry, whatever holds it. Its id is the [`PromotionId`] of its root cause, so
//! it stays the same when a lesson is made of it, and the L1 problem behind a lesson is not listed
//! a second time. A forget takes all of it: the evidence with a tombstone, the lesson, and the L1
//! problem.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use adam_core::Timestamp;
use async_trait::async_trait;

use crate::catalog::{bounded, check_agents, page_of};
use crate::{
    Attempt, Audience, CatalogEntry, CatalogPage, CatalogQuery, DynEvidence, DynEvidenceScopes,
    DynMemory, DynMemoryScopes, DynSiMemory, EvidenceRecord, Holder, Lesson, MemoryCatalog,
    MemoryError, MemoryResult, Outcome, Place, PlaceSummary, ProjectRole, PromotionId, Provenance,
    Reader, Scope, Source, Tier,
};

/// A project as its members know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectName {
    /// The project's id.
    pub id: String,
    /// What it is called.
    pub name: Option<String>,
}

/// Who is in which project. The host answers from its own source of members, asked at every call,
/// so a person who was taken out reads nothing from the next call on.
#[async_trait]
pub trait ProjectMembers: Send + Sync + 'static {
    /// What `reader` is in `project`; `None` when they are not in it, or there is no such project.
    ///
    /// # Errors
    ///
    /// A backend failure. The call that asked then fails too, and reads nothing.
    async fn role(&self, reader: &Reader, project: &str) -> MemoryResult<Option<ProjectRole>>;

    /// The projects `reader` is in.
    ///
    /// # Errors
    ///
    /// A backend failure.
    async fn projects(&self, reader: &Reader) -> MemoryResult<Vec<ProjectName>>;
}

/// A [`ProjectMembers`] held behind an `Arc`.
pub type DynProjectMembers = Arc<dyn ProjectMembers>;

/// Nobody is in any project: a host that has no source of members. Every project is then a place
/// that does not exist.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoProjects;

#[async_trait]
impl ProjectMembers for NoProjects {
    async fn role(&self, _: &Reader, _: &str) -> MemoryResult<Option<ProjectRole>> {
        Ok(None)
    }
    async fn projects(&self, _: &Reader) -> MemoryResult<Vec<ProjectName>> {
        Ok(Vec::new())
    }
}

/// The project the reader's own statement names ([`Reader::member_of`]), and no other: for a host
/// that is told who is in a project with every call, by the one that knows it.
#[derive(Clone, Copy, Debug, Default)]
pub struct StatedMembers;

#[async_trait]
impl ProjectMembers for StatedMembers {
    async fn role(&self, reader: &Reader, project: &str) -> MemoryResult<Option<ProjectRole>> {
        let stated = reader.membership();
        Ok(stated.and_then(|(id, role)| (id == project).then_some(role)))
    }
    async fn projects(&self, reader: &Reader) -> MemoryResult<Vec<ProjectName>> {
        let stated = reader.membership().map(|(id, _)| ProjectName {
            id: id.to_owned(),
            name: None,
        });
        Ok(stated.into_iter().collect())
    }
}

/// The id a person opens a conversation with, from the one the host stored; `None` for one nobody
/// can open.
type OpenAs = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The [`MemoryCatalog`] over L1, L2 or both. See the module's note.
///
/// It reads the memory of a place through [`Scope::of`], the scope the runs of that place write, so
/// a request can never reach another person's. It lists what a run would recall: a retired lesson
/// is not shown.
#[derive(Clone)]
pub struct StoreCatalog {
    l1: Option<DynSiMemory>,
    l2: Option<(DynMemoryScopes, DynEvidenceScopes)>,
    members: DynProjectMembers,
    agents: Vec<String>,
    open_as: OpenAs,
}

impl Default for StoreCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl StoreCatalog {
    /// A catalog over no store: give it at least one.
    #[must_use]
    pub fn new() -> Self {
        Self {
            l1: None,
            l2: None,
            members: Arc::new(NoProjects),
            agents: Vec::new(),
            open_as: Arc::new(|id| Some(id.to_owned())),
        }
    }

    /// The L1 this process holds.
    #[must_use]
    pub fn l1(mut self, l1: DynSiMemory) -> Self {
        self.l1 = Some(l1);
        self
    }

    /// The deployment's L2: its lessons, and the evidence the promotion pass files. They come
    /// together, because a lesson forgotten without its evidence would be made again.
    #[must_use]
    pub fn l2(mut self, lessons: DynMemoryScopes, evidence: DynEvidenceScopes) -> Self {
        self.l2 = Some((lessons, evidence));
        self
    }

    /// Who is in which project. Default: [`NoProjects`].
    #[must_use]
    pub fn members(mut self, members: DynProjectMembers) -> Self {
        self.members = members;
        self
    }

    /// An agent [`places`](MemoryCatalog::places) always looks at. L2 can't be asked which agents a
    /// person has a memory with, so an agent that serves its own names itself.
    #[must_use]
    pub fn agent(mut self, agent: impl Into<String>) -> Self {
        self.agents.push(agent.into());
        self
    }

    /// How a stored conversation id becomes the one a person opens it with. One that answers `None`
    /// is counted and never named. Default: the id as it is.
    #[must_use]
    pub fn open_as(
        mut self,
        open_as: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.open_as = Arc::new(open_as);
        self
    }

    /// The reader's role in `place`: `None` for a place of their own.
    async fn role(&self, reader: &Reader, place: &Place) -> MemoryResult<Option<ProjectRole>> {
        reader.validate()?;
        place.validate()?;
        match place {
            Place::Person | Place::Agent(_) => Ok(None),
            Place::Project(id) => match self.members.role(reader, id).await? {
                Some(role) => Ok(Some(role)),
                None => Err(MemoryError::PlaceNotFound),
            },
        }
    }

    fn opened(&self, reader: &Reader, place: &Place) -> Opened {
        let scope = Scope::of(reader, place);
        let l2 = self
            .l2
            .as_ref()
            .zip(scope.memory_scope())
            .map(|((lessons, evidence), l2)| (lessons.open(&l2), evidence.open(&l2)));
        Opened {
            audience: scope.audience(),
            l1: self.l1.clone(),
            l2,
            scope,
        }
    }

    /// The agents of this process's L1 that `reader` has a memory with.
    async fn agents_of(&self, reader: &Reader) -> MemoryResult<Vec<String>> {
        let Some(l1) = &self.l1 else {
            return Ok(Vec::new());
        };
        let scopes = l1.scopes().await?;
        Ok(scopes
            .iter()
            .filter_map(|scope| match scope.holder() {
                Holder::Agent { person, agent } if person == reader.as_str() => Some(agent.clone()),
                _ => None,
            })
            .collect())
    }

    /// The problem as the reader sees it; `None` for evidence that nothing else goes with.
    fn entry(&self, id: &PromotionId, held: &Held, whose: &Whose<'_>) -> Option<CatalogEntry> {
        let is_theirs =
            |attempt: &Attempt| attempt.provenance.person.as_deref() == Some(whose.reader.as_str());
        // One attempt of somebody else is enough to make it more than the reader's, and so is a chat
        // that only the evidence names: another agent met the problem there, or L1 swept it.
        let here: BTreeSet<&String> = held
            .attempts()
            .map(|attempt| &attempt.provenance.conversation)
            .collect();
        let started_by_reader = !here.is_empty()
            && held.attempts().all(is_theirs)
            && held.evidence.iter().all(|record| {
                record.conversations as usize <= here.len()
                    && record
                        .sources
                        .iter()
                        .all(|s| here.contains(&s.conversation))
            });
        let tier = if held.lesson.is_some() {
            Tier::Shared
        } else {
            Tier::Local
        };
        let can_forget = whose
            .role
            .is_none_or(|role| role.may_forget(tier, started_by_reader));
        let (sources, conversations) = self.sources(held, whose.place);
        let blank = CatalogEntry {
            id: id.as_str().to_owned(),
            tier,
            root_cause: String::new(),
            remedy: String::new(),
            rationale: String::new(),
            sources,
            conversations,
            device: None,
            created: Timestamp::UNIX_EPOCH,
            updated: Timestamp::UNIX_EPOCH,
            can_forget,
        };
        if let Some(lesson) = &held.lesson {
            return Some(CatalogEntry {
                root_cause: lesson.root_cause.clone(),
                remedy: lesson.remedy.clone(),
                rationale: lesson.rationale.clone(),
                created: lesson.created,
                updated: lesson.updated,
                ..blank
            });
        }
        let newest = held.problems.iter().max_by_key(|problem| problem.updated)?;
        // What an agent would be told to do: the last remedy that worked, else the last one tried.
        let worked = |attempt: &&Attempt| {
            let seen = attempt.observed.as_ref();
            seen.is_some_and(|seen| seen.outcome == Outcome::Success)
        };
        let latest = |attempt: &&Attempt| attempt.recorded;
        let told = held
            .attempts()
            .filter(worked)
            .max_by_key(latest)
            .or_else(|| held.attempts().max_by_key(latest));
        let created = held.problems.iter().map(|problem| problem.created).min();
        Some(CatalogEntry {
            root_cause: newest.root_cause.clone(),
            remedy: told.map(|a| a.remedy.clone()).unwrap_or_default(),
            rationale: told.map(|a| a.rationale.clone()).unwrap_or_default(),
            created: created.unwrap_or(newest.created),
            updated: newest.updated,
            ..blank
        })
    }

    /// The conversations an entry came from, the newest first, and how many there were: those of
    /// its L1 attempts, and those the evidence kept when the attempts are elsewhere or swept.
    fn sources(&self, held: &Held, place: &Place) -> (Vec<Source>, u32) {
        let from_l1 = held.attempts().map(|attempt| {
            let from = &attempt.provenance;
            (&from.conversation, from.agent.as_ref(), attempt.recorded)
        });
        let from_l2 = held.evidence.iter().flat_map(|record| &record.sources);
        let from_l2 = from_l2.map(|from| (&from.conversation, from.agent.as_ref(), from.at));
        let mut found: BTreeMap<(&String, Option<&String>), Timestamp> = BTreeMap::new();
        for (conversation, agent, at) in from_l1.chain(from_l2) {
            if conversation != Provenance::UNNAMED {
                let last = found.entry((conversation, agent)).or_insert(at);
                *last = at.max(*last);
            }
        }
        let distinct: BTreeSet<&String> = found.keys().map(|(id, _)| *id).collect();
        // The evidence counts more chats than it names, when there were many.
        let counted = held.evidence.iter().map(|record| record.conversations);
        let counted = counted.max().unwrap_or(0);
        let count = u32::try_from(distinct.len())
            .unwrap_or(u32::MAX)
            .max(counted);
        let mut sources: Vec<Source> = found
            .into_iter()
            .filter_map(|((conversation, agent), at)| {
                let agent = match (agent, place) {
                    (Some(agent), _) | (None, Place::Agent(agent)) => agent.clone(),
                    (None, Place::Person | Place::Project(_)) => String::new(),
                };
                Some(Source {
                    conversation: (self.open_as)(conversation)?,
                    agent,
                    at,
                })
            })
            .collect();
        sources.sort_by(|a, b| (b.at, &a.conversation).cmp(&(a.at, &b.conversation)));
        (sources, count)
    }
}

/// Who reads which place, and as what.
struct Whose<'a> {
    reader: &'a Reader,
    place: &'a Place,
    role: Option<ProjectRole>,
}

/// Everything the stores hold of one problem.
#[derive(Default)]
struct Held {
    lesson: Option<Lesson>,
    /// More than one when the root cause was written in two ways that mean the same.
    problems: Vec<crate::Problem>,
    evidence: Vec<EvidenceRecord>,
}

impl Held {
    fn attempts(&self) -> impl Iterator<Item = &Attempt> {
        self.problems.iter().flat_map(|problem| &problem.attempts)
    }

    /// Every way its root cause is written: a lesson and an L1 problem are deleted by the exact text.
    fn spellings(&self) -> BTreeSet<&str> {
        let lesson = self.lesson.iter().map(|lesson| lesson.root_cause.as_str());
        let problems = self.problems.iter().map(|p| p.root_cause.as_str());
        let evidence = self.evidence.iter().map(|e| e.root_cause.as_str());
        lesson.chain(problems).chain(evidence).collect()
    }
}

/// The stores of one place, opened for its scope.
struct Opened {
    scope: Scope,
    audience: Audience,
    l1: Option<DynSiMemory>,
    l2: Option<(DynMemory, DynEvidence)>,
}

impl Opened {
    /// What the stores hold, by problem. Without the evidence, what is listed is the same but for
    /// the sources.
    async fn held(&self, with_evidence: bool) -> MemoryResult<BTreeMap<PromotionId, Held>> {
        let mut held: BTreeMap<PromotionId, Held> = BTreeMap::new();
        let id = |root_cause: &str| PromotionId::of(root_cause, &self.audience);
        if let Some((lessons, evidence)) = &self.l2 {
            for lesson in lessons.recall(&self.audience).await? {
                let one = held.entry(id(&lesson.root_cause)).or_default();
                // The freshest comes first.
                one.lesson.get_or_insert(lesson);
            }
            if with_evidence {
                for record in evidence.gather(Timestamp::UNIX_EPOCH).await? {
                    if record.audience == self.audience {
                        let one = held.entry(record.promotion_id.clone()).or_default();
                        one.evidence.push(record);
                    }
                }
            }
        }
        if let Some(l1) = &self.l1 {
            for problem in l1.recall(&self.scope).await? {
                let one = held.entry(id(&problem.root_cause)).or_default();
                one.problems.push(problem);
            }
        }
        Ok(held)
    }

    /// Delete a problem from everywhere.
    ///
    /// The evidence goes first and leaves its tombstone, so no pass makes the lesson again. L1 goes
    /// last: until then the entry is still listed, so a forget that failed half way can be repeated.
    async fn forget(&self, held: &Held) -> MemoryResult<()> {
        for root_cause in held.spellings() {
            if let Some((lessons, evidence)) = &self.l2 {
                crate::forget_lesson(lessons, evidence, &self.audience, root_cause).await?;
            }
        }
        for root_cause in held.spellings() {
            if let Some(l1) = &self.l1 {
                // Also when this copy does not hold it: the tombstone tells the others.
                l1.forget(&self.scope, root_cause).await?;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl MemoryCatalog for StoreCatalog {
    async fn places(&self, reader: &Reader, agents: &[String]) -> MemoryResult<Vec<PlaceSummary>> {
        reader.validate()?;
        check_agents(agents)?;
        let mut places = BTreeMap::from([(Place::Person, None)]);
        for project in self.members.projects(reader).await? {
            places.insert(Place::Project(project.id), project.name);
        }
        let known = self.agents_of(reader).await?;
        for agent in agents.iter().chain(&self.agents).chain(&known) {
            places.insert(Place::Agent(agent.clone()), None);
        }
        let mut found = Vec::new();
        for (place, name) in places {
            let held = self.opened(reader, &place).held(false).await?;
            if !held.is_empty() {
                let count = held.len() as u64;
                found.push(PlaceSummary { place, name, count });
            }
        }
        Ok(found)
    }

    async fn list(
        &self,
        reader: &Reader,
        place: &Place,
        query: &CatalogQuery,
    ) -> MemoryResult<CatalogPage> {
        let role = self.role(reader, place).await?;
        query.validate()?;
        let whose = Whose {
            reader,
            place,
            role,
        };
        let held = self.opened(reader, place).held(true).await?;
        let entries = held
            .iter()
            .filter_map(|(id, held)| self.entry(id, held, &whose))
            .collect();
        page_of(entries, query)
    }

    async fn forget(&self, reader: &Reader, place: &Place, id: &str) -> MemoryResult<bool> {
        let role = self.role(reader, place).await?;
        bounded("entry id", id)?;
        let whose = Whose {
            reader,
            place,
            role,
        };
        let opened = self.opened(reader, place);
        let held = opened.held(true).await?;
        let Some((key, held)) = held.iter().find(|(key, _)| key.as_str() == id) else {
            return Ok(false);
        };
        match self.entry(key, held, &whose) {
            // Evidence alone is nothing the reader saw.
            None => Ok(false),
            Some(entry) if !entry.can_forget => Err(MemoryError::ForgetDenied),
            Some(_) => {
                opened.forget(held).await?;
                Ok(true)
            }
        }
    }

    async fn forget_all(&self, reader: &Reader, place: &Place) -> MemoryResult<u64> {
        let role = self.role(reader, place).await?;
        let whose = Whose {
            reader,
            place,
            role,
        };
        let opened = self.opened(reader, place);
        let mut gone: BTreeSet<PromotionId> = BTreeSet::new();
        let mut count = 0;
        // L1 shows the freshest up to its bound, so what was hidden shows after the first round. An
        // id is taken once: one that is written again meanwhile is not chased.
        loop {
            let before = gone.len();
            for (id, held) in opened.held(true).await? {
                let entry = self.entry(&id, &held, &whose);
                let may = entry.as_ref().map_or_else(
                    // Evidence that never became a lesson came from several chats, like one.
                    || role.is_none_or(|role| role.may_forget(Tier::Shared, false)),
                    |entry| entry.can_forget,
                );
                if may && !gone.contains(&id) {
                    opened.forget(&held).await?;
                    count += u64::from(entry.is_some());
                    gone.insert(id);
                }
            }
            if gone.len() == before {
                return Ok(count);
            }
        }
    }
}
