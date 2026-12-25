//! The memory catalog: what a person sees of the memories, and may delete.
//!
//! [`SiMemory`](crate::SiMemory) and [`Memory`](crate::Memory) are what an *agent* uses. A
//! [`MemoryCatalog`] is what the *person* uses: one list and one forget over both tiers, for one
//! [`Place`] at a time (ADR 0107, slice M4, amended 2026-12-25). The host builds the [`Reader`] from
//! the statement it verified, never from the request, so a request can name a place and never a
//! person. [`InProcessCatalog`](crate::InProcessCatalog) is the reference and the fake a client is
//! built against.

use std::sync::Arc;

use adam_core::Timestamp;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{MemoryError, MemoryResult};

/// The entries one page holds when the query names no limit.
pub const DEFAULT_PAGE: usize = 50;

/// The most entries one page holds; a larger limit is this one.
pub const MAX_PAGE: usize = 100;

/// The most bytes a search text, a place's id, an entry's id or a cursor may hold.
pub const MAX_QUERY_BYTES: usize = 128;

/// Whose memory an entry is. Every entry has exactly one place and never moves to another.
///
/// A closed set on purpose: a new kind of place must fail to compile in every host and adapter.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Place {
    /// What every agent of the reader's may use, and no other person's.
    Person,
    /// A project's: every member reads it.
    Project(String),
    /// What one agent learned with the reader. Another person who uses the same agent has a
    /// memory of their own.
    Agent(String),
}

impl Place {
    /// Refuse an id that is empty or too long.
    ///
    /// # Errors
    ///
    /// [`MemoryError::EmptyField`] or [`MemoryError::TooManyBytes`].
    pub fn validate(&self) -> MemoryResult<()> {
        match self {
            Self::Person => Ok(()),
            Self::Project(id) | Self::Agent(id) => {
                if id.trim().is_empty() {
                    return Err(MemoryError::EmptyField { field: "place id" });
                }
                bounded("place id", id)
            }
        }
    }
}

/// Which memory holds an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// L1: one agent learned it, and it has not been promoted.
    Local,
    /// L2: it held in several places and a reviewer approved it.
    Shared,
}

/// What a person is in a project. The host reads it from its own source of members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    /// Owns the project.
    Owner,
    /// Runs it with the owner.
    Manager,
    /// Works in it.
    Member,
}

impl ProjectRole {
    /// Whether this role may delete an entry of `tier`, where `started_by_reader` says that the
    /// reader started the run that made it.
    ///
    /// A shared entry comes from the runs of several people, so no single member may delete it.
    #[must_use]
    pub fn may_forget(self, tier: Tier, started_by_reader: bool) -> bool {
        match self {
            Self::Owner | Self::Manager => true,
            Self::Member => tier == Tier::Local && started_by_reader,
        }
    }
}

/// The person who reads. The host builds it from the statement it verified.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Reader(String);

impl Reader {
    /// The verified person `subject`.
    #[must_use]
    pub fn new(subject: impl Into<String>) -> Self {
        Self(subject.into())
    }

    /// The person's subject.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Refuse an empty subject, before anything is read.
    ///
    /// # Errors
    ///
    /// [`MemoryError::EmptyField`].
    pub fn validate(&self) -> MemoryResult<()> {
        if self.0.trim().is_empty() {
            return Err(MemoryError::EmptyField { field: "reader" });
        }
        Ok(())
    }
}

/// A conversation an entry came from. Only one the reader may open is ever listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// The conversation's id, as the host knows it.
    pub conversation: String,
    /// The agent that learned it there.
    pub agent: String,
    /// When.
    pub at: Timestamp,
}

/// One memory, as a person sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    /// Opaque, and unique in its place.
    pub id: String,
    /// Which memory holds it.
    pub tier: Tier,
    /// The problem, scrubbed when it was stored.
    pub root_cause: String,
    /// What to do about it.
    pub remedy: String,
    /// Why it holds. Empty when nobody said.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rationale: String,
    /// The conversations it came from that the reader may open.
    pub sources: Vec<Source>,
    /// How many conversations it came from, those the reader may not open included.
    pub conversations: u32,
    /// The id of the device that holds it, never its name, when it is on one device only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// When it was first stored.
    pub created: Timestamp,
    /// When it last changed.
    pub updated: Timestamp,
    /// Whether this reader may delete it. A client shows the action from this alone.
    pub can_forget: bool,
}

/// What to list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogQuery {
    /// One tier, or both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<Tier>,
    /// A text the root cause, the remedy or the rationale holds, whatever its case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// Only what came from this conversation. One the reader may not open answers no entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The `next` of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// How many entries, from 1 to [`MAX_PAGE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl CatalogQuery {
    /// Refuse a text that is too long.
    ///
    /// # Errors
    ///
    /// [`MemoryError::TooManyBytes`].
    pub fn validate(&self) -> MemoryResult<()> {
        bounded("search", self.search.as_deref().unwrap_or_default())?;
        bounded(
            "conversation",
            self.conversation.as_deref().unwrap_or_default(),
        )?;
        bounded("cursor", self.cursor.as_deref().unwrap_or_default())
    }

    /// The page size: [`DEFAULT_PAGE`] when none is named, and always from 1 to [`MAX_PAGE`].
    #[must_use]
    pub fn page_size(&self) -> usize {
        self.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE)
    }
}

/// A page of entries, the last changed first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    /// The entries.
    pub entries: Vec<CatalogEntry>,
    /// Where the next page starts; absent on the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// What a person sees of the memories, and may delete.
#[async_trait]
pub trait MemoryCatalog: Send + Sync + 'static {
    /// A page of the entries of `place` that `reader` may read.
    ///
    /// Membership is read at each call: a person who left a project reads nothing of it from the
    /// next call on.
    ///
    /// # Errors
    ///
    /// [`MemoryError::PlaceNotFound`] for a project the reader is not in, the same as for one that
    /// does not exist; a refusal of the query; or a backend failure.
    async fn list(
        &self,
        reader: &Reader,
        place: &Place,
        query: &CatalogQuery,
    ) -> MemoryResult<CatalogPage>;

    /// Delete the entry `id` of `place` from both tiers, and say whether there was one.
    ///
    /// The lesson, its evidence and the L1 entries it came from go together, and evidence that was
    /// already gathered never makes the lesson again. An entry that is not there is `Ok(false)`,
    /// so a retried forget lands once.
    ///
    /// # Errors
    ///
    /// [`MemoryError::PlaceNotFound`] as in [`list`](Self::list), [`MemoryError::ForgetDenied`] for
    /// an entry the reader sees and may not delete, or a backend failure.
    async fn forget(&self, reader: &Reader, place: &Place, id: &str) -> MemoryResult<bool>;
}

/// A [`MemoryCatalog`] held behind an `Arc`.
pub type DynMemoryCatalog = Arc<dyn MemoryCatalog>;

/// Refuse a text over [`MAX_QUERY_BYTES`].
pub(crate) fn bounded(field: &'static str, text: &str) -> MemoryResult<()> {
    if text.len() > MAX_QUERY_BYTES {
        return Err(MemoryError::TooManyBytes {
            field,
            bytes: text.len(),
            limit: MAX_QUERY_BYTES,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_place_crosses_the_wire_as_its_kind_and_id() {
        for (place, wire) in [
            (Place::Person, json!({"kind": "person"})),
            (
                Place::Project("p-1".to_owned()),
                json!({"kind": "project", "id": "p-1"}),
            ),
            (
                Place::Agent("writer".to_owned()),
                json!({"kind": "agent", "id": "writer"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&place).unwrap(), wire);
            assert_eq!(serde_json::from_value::<Place>(wire).unwrap(), place);
        }
        assert!(serde_json::from_value::<Place>(json!({"kind": "everyone"})).is_err());
    }

    #[test]
    fn a_query_that_names_a_person_is_refused() {
        let query = json!({"tier": "shared", "search": "customs", "person": "someone-else"});
        assert!(serde_json::from_value::<CatalogQuery>(query).is_err());
    }

    #[test]
    fn only_the_owner_and_managers_delete_what_several_people_taught() {
        for role in [ProjectRole::Owner, ProjectRole::Manager] {
            assert!(role.may_forget(Tier::Shared, false));
            assert!(role.may_forget(Tier::Local, false));
        }
        assert!(ProjectRole::Member.may_forget(Tier::Local, true));
        assert!(!ProjectRole::Member.may_forget(Tier::Local, false));
        assert!(!ProjectRole::Member.may_forget(Tier::Shared, true));
    }

    #[test]
    fn a_page_is_never_empty_by_request_nor_over_the_bound() {
        let size = |limit| {
            CatalogQuery {
                limit,
                ..CatalogQuery::default()
            }
            .page_size()
        };
        assert_eq!(size(None), DEFAULT_PAGE);
        assert_eq!(size(Some(0)), 1);
        assert_eq!(size(Some(usize::MAX)), MAX_PAGE);
    }
}
