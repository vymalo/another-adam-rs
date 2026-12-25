//! [`InProcessCatalog`]: the reference [`MemoryCatalog`], in the process's memory. It is the fake a
//! client and a page are built against; [`InProcessCatalog::put`] is how a test fills it.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;

use crate::catalog::bounded;
use crate::{
    CatalogEntry, CatalogPage, CatalogQuery, MemoryCatalog, MemoryError, MemoryResult, Place,
    ProjectRole, Reader,
};

/// An entry, and who started the run that made it.
struct Stored {
    entry: CatalogEntry,
    started_by: String,
}

#[derive(Default)]
struct State {
    /// The entries of each owner: a person's own places are apart, a project's is shared.
    entries: BTreeMap<(Option<String>, Place), Vec<Stored>>,
    /// The members of each project.
    members: BTreeMap<String, BTreeMap<String, ProjectRole>>,
}

impl State {
    /// The reader's role in `place`: `None` for a place of their own.
    fn role(&self, reader: &Reader, place: &Place) -> MemoryResult<Option<ProjectRole>> {
        match place {
            Place::Person | Place::Agent(_) => Ok(None),
            Place::Project(id) => self
                .members
                .get(id)
                .and_then(|members| members.get(reader.as_str()))
                .copied()
                .map(Some)
                .ok_or(MemoryError::PlaceNotFound),
        }
    }
}

/// The key of a place's entries: a person's own places carry the person, a project's does not.
fn key(reader: &Reader, place: &Place) -> (Option<String>, Place) {
    let owner = match place {
        Place::Person | Place::Agent(_) => Some(reader.as_str().to_owned()),
        Place::Project(_) => None,
    };
    (owner, place.clone())
}

fn may_forget(role: Option<ProjectRole>, stored: &Stored, reader: &Reader) -> bool {
    role.is_none_or(|role| role.may_forget(stored.entry.tier, stored.started_by == reader.as_str()))
}

/// Where an entry stands in the list: the last changed first, then by id.
fn position(entry: &CatalogEntry) -> (std::cmp::Reverse<i64>, &str) {
    (
        std::cmp::Reverse(entry.updated.0.as_microsecond()),
        &entry.id,
    )
}

fn holds(entry: &CatalogEntry, needle: &str) -> bool {
    [&entry.root_cause, &entry.remedy, &entry.rationale]
        .iter()
        .any(|text| text.to_lowercase().contains(needle))
}

/// The in-process [`MemoryCatalog`]. Clones share one store.
#[derive(Clone, Default)]
pub struct InProcessCatalog {
    state: Arc<RwLock<State>>,
}

impl InProcessCatalog {
    /// An empty catalog.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Put `entry` in `place`, from a run that `person` started. For a place of a person's own,
    /// that person is its owner. An entry with the same id is replaced. `can_forget` is worked out
    /// at each read, so the value given here does not matter.
    pub async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry) {
        let mut state = self.state.write().await;
        let entries = state.entries.entry(key(person, place)).or_default();
        entries.retain(|stored| stored.entry.id != entry.id);
        entries.push(Stored {
            entry,
            started_by: person.as_str().to_owned(),
        });
    }

    /// Make `person` a member of `project` with `role`, or take them out with `None`.
    pub async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>) {
        let mut state = self.state.write().await;
        let members = state.members.entry(project.to_owned()).or_default();
        match role {
            Some(role) => members.insert(person.as_str().to_owned(), role),
            None => members.remove(person.as_str()),
        };
    }
}

#[async_trait]
impl MemoryCatalog for InProcessCatalog {
    async fn list(
        &self,
        reader: &Reader,
        place: &Place,
        query: &CatalogQuery,
    ) -> MemoryResult<CatalogPage> {
        reader.validate()?;
        place.validate()?;
        query.validate()?;
        let state = self.state.read().await;
        let role = state.role(reader, place)?;
        let after = query.cursor.as_deref().map(parse_cursor).transpose()?;
        let needle = query.search.as_deref().unwrap_or_default().to_lowercase();
        let mut found: Vec<&Stored> = state
            .entries
            .get(&key(reader, place))
            .into_iter()
            .flatten()
            .filter(|stored| query.tier.is_none_or(|tier| stored.entry.tier == tier))
            .filter(|stored| holds(&stored.entry, &needle))
            .filter(|stored| {
                query.conversation.as_ref().is_none_or(|wanted| {
                    let sources = &stored.entry.sources;
                    sources.iter().any(|source| &source.conversation == wanted)
                })
            })
            .filter(|stored| {
                after.is_none_or(|(at, id)| position(&stored.entry) > (std::cmp::Reverse(at), id))
            })
            .collect();
        found.sort_by(|a, b| position(&a.entry).cmp(&position(&b.entry)));
        let more = found.len() > query.page_size();
        found.truncate(query.page_size());
        let next = found
            .last()
            .filter(|_| more)
            .map(|last| cursor(&last.entry));
        let entries = found
            .into_iter()
            .map(|stored| CatalogEntry {
                can_forget: may_forget(role, stored, reader),
                ..stored.entry.clone()
            })
            .collect();
        Ok(CatalogPage { entries, next })
    }

    async fn forget(&self, reader: &Reader, place: &Place, id: &str) -> MemoryResult<bool> {
        reader.validate()?;
        place.validate()?;
        bounded("entry id", id)?;
        let mut state = self.state.write().await;
        let role = state.role(reader, place)?;
        let Some(entries) = state.entries.get_mut(&key(reader, place)) else {
            return Ok(false);
        };
        let Some(at) = entries.iter().position(|stored| stored.entry.id == id) else {
            return Ok(false);
        };
        if !may_forget(role, &entries[at], reader) {
            return Err(MemoryError::ForgetDenied);
        }
        entries.remove(at);
        Ok(true)
    }
}

/// The cursor after `entry`. It names a position, not an entry, so a page that follows one whose
/// last entry was just deleted still starts at the right place.
fn cursor(entry: &CatalogEntry) -> String {
    format!("{}.{}", entry.updated.0.as_microsecond(), entry.id)
}

fn parse_cursor(cursor: &str) -> MemoryResult<(i64, &str)> {
    cursor
        .split_once('.')
        .and_then(|(at, id)| Some((at.parse().ok()?, id)))
        .ok_or(MemoryError::BadCursor)
}
