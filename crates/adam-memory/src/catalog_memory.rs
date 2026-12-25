//! [`InProcessCatalog`]: the reference [`MemoryCatalog`], in the process's memory. It is the fake a
//! client and a page are built against; [`InProcessCatalog::put`] is how a test fills it.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;

use crate::catalog::{bounded, check_agents, page_of};
use crate::{
    CatalogEntry, CatalogPage, CatalogQuery, MemoryCatalog, MemoryError, MemoryResult, Place,
    PlaceSummary, ProjectRole, Reader, SeenDevice,
};

/// An entry, and who started the run that made it.
struct Stored {
    entry: CatalogEntry,
    started_by: String,
}

/// A person's own places carry the person, a project's does not.
type Key = (Option<String>, Place);

#[derive(Default)]
struct State {
    /// The entries of each owner: a person's own places are apart, a project's is shared.
    entries: BTreeMap<Key, Vec<Stored>>,
    /// The devices of each person that keep a copy of a place.
    devices: BTreeMap<(String, Place), Vec<SeenDevice>>,
    names: BTreeMap<Place, String>,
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

fn key(reader: &Reader, place: &Place) -> Key {
    let owner = match place {
        Place::Person | Place::Agent(_) => Some(reader.as_str().to_owned()),
        Place::Project(_) => None,
    };
    (owner, place.clone())
}

fn may_forget(role: Option<ProjectRole>, stored: &Stored, reader: &Reader) -> bool {
    role.is_none_or(|role| role.may_forget(stored.entry.tier, stored.started_by == reader.as_str()))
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

    /// Say which devices of `person` keep a copy of `place`.
    pub async fn set_devices(&self, person: &Reader, place: &Place, devices: Vec<SeenDevice>) {
        let mut state = self.state.write().await;
        let whose = (person.as_str().to_owned(), place.clone());
        state.devices.insert(whose, devices);
    }

    /// Call `place` something. A place nobody named has no name.
    pub async fn set_name(&self, place: Place, name: impl Into<String>) {
        self.state.write().await.names.insert(place, name.into());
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
    async fn places(&self, reader: &Reader, agents: &[String]) -> MemoryResult<Vec<PlaceSummary>> {
        reader.validate()?;
        check_agents(agents)?;
        let state = self.state.read().await;
        // The store knows every place of its own, so `agents` adds nothing here.
        Ok(state
            .entries
            .iter()
            .filter(|((owner, place), entries)| {
                owner
                    .as_deref()
                    .is_none_or(|owner| owner == reader.as_str())
                    && !entries.is_empty()
                    && state.role(reader, place).is_ok()
            })
            .map(|((_, place), entries)| (place.clone(), entries.len()))
            .collect::<BTreeMap<_, _>>()
            .into_iter()
            .map(|(place, count)| PlaceSummary {
                name: state.names.get(&place).cloned(),
                place,
                count: count as u64,
            })
            .collect())
    }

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
        let entries = state
            .entries
            .get(&key(reader, place))
            .into_iter()
            .flatten()
            .map(|stored| CatalogEntry {
                can_forget: may_forget(role, stored, reader),
                ..stored.entry.clone()
            })
            .collect();
        let devices = state
            .devices
            .get(&(reader.as_str().to_owned(), place.clone()));
        Ok(CatalogPage {
            devices: devices.cloned().unwrap_or_default(),
            ..page_of(entries, query)?
        })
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

    async fn forget_all(&self, reader: &Reader, place: &Place) -> MemoryResult<u64> {
        reader.validate()?;
        place.validate()?;
        let mut state = self.state.write().await;
        let role = state.role(reader, place)?;
        let Some(entries) = state.entries.get_mut(&key(reader, place)) else {
            return Ok(0);
        };
        let held = entries.len();
        entries.retain(|stored| !may_forget(role, stored, reader));
        Ok((held - entries.len()) as u64)
    }
}
