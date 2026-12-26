//! The memory catalog: what a person sees of the memories, and may delete.
//!
//! [`SiMemory`](crate::SiMemory) and [`Memory`](crate::Memory) are what an *agent* uses. A
//! [`MemoryCatalog`] is what the *person* uses: one list and one forget over both tiers, for one
//! [`Place`] at a time (ADR 0107, slice M4, amended 2026-12-25). The host builds the [`Reader`] from
//! the statement it verified, never from the request, so a request can name a place and never a
//! person. [`InProcessCatalog`](crate::InProcessCatalog) is the reference and the fake a client is
//! built against.

use std::cmp::Reverse;
use std::sync::Arc;

use adam_core::Timestamp;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{MemoryError, MemoryResult};

/// The entries one page holds when the query names no limit.
pub const DEFAULT_PAGE: usize = 50;

/// The most entries one page holds; a larger limit is this one.
pub const MAX_PAGE: usize = 100;

/// The most agents a [`places`](MemoryCatalog::places) call names.
pub const MAX_AGENTS: usize = 100;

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
pub struct Reader {
    subject: String,
    member: Option<(String, ProjectRole)>,
}

impl Reader {
    /// The verified person `subject`.
    #[must_use]
    pub fn new(subject: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            member: None,
        }
    }

    /// The same person as a member of `project`, where the statement the host verified says so. It
    /// is good for the one call the statement came with: [`StatedMembers`](crate::StatedMembers).
    #[must_use]
    pub fn member_of(mut self, project: impl Into<String>, role: ProjectRole) -> Self {
        self.member = Some((project.into(), role));
        self
    }

    /// The project the statement named, and what the person is in it.
    #[must_use]
    pub fn membership(&self) -> Option<(&str, ProjectRole)> {
        let (project, role) = self.member.as_ref()?;
        Some((project, *role))
    }

    /// The person's subject.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.subject
    }

    /// Refuse an empty subject, before anything is read.
    ///
    /// # Errors
    ///
    /// [`MemoryError::EmptyField`].
    pub fn validate(&self) -> MemoryResult<()> {
        if self.subject.trim().is_empty() {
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
    /// How many entries, from 1 to [`MAX_PAGE`]. A client on the protobuf wire sends it as `50.0`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "whole_number"
    )]
    pub limit: Option<usize>,
}

/// A count, written as `50` or, by a wire that has only doubles, as `50.0`.
fn whole_number<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<usize>, D::Error> {
    let Some(number) = Option::<serde_json::Number>::deserialize(from)? else {
        return Ok(None);
    };
    let whole = number.as_u64().or_else(|| {
        number
            .as_f64()
            .filter(|n| n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(n))
            .and_then(|n| format!("{n:.0}").parse().ok())
    });
    whole
        .and_then(|n| usize::try_from(n).ok())
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom("a whole number"))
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

/// A device of the reader's that keeps a copy of the place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenDevice {
    /// The device's id, never its name: the caller looks that up.
    pub device: String,
    /// When its copy was last heard from.
    pub seen_at: Timestamp,
}

/// One place that holds something the reader may read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSummary {
    /// The place.
    pub place: Place,
    /// What it is called. Absent when the catalog knows the id alone, which the caller then looks up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How many entries a [`list`](MemoryCatalog::list) with no filter holds, over all its pages.
    pub count: u64,
}

/// A page of entries, the last changed first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    /// The entries.
    pub entries: Vec<CatalogEntry>,
    /// The reader's own devices that keep a copy of this place, on every page. Empty when the
    /// catalog hears from none; another member's device is never one of them.
    #[serde(default)]
    pub devices: Vec<SeenDevice>,
    /// Where the next page starts; absent on the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// What a person sees of the memories, and may delete.
#[async_trait]
pub trait MemoryCatalog: Send + Sync + 'static {
    /// The places that hold something `reader` may read, each with how much: the reader's own first,
    /// then projects, then agents, by id. A place that holds nothing is left out.
    ///
    /// `agents` names agents to look at besides those the catalog knows of itself: whoever shows the
    /// list knows which agents the reader has. It never shows more than the reader may read, because
    /// what an agent learned with somebody else is not the reader's place.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// [`MemoryError::TooManyAgents`] over [`MAX_AGENTS`], a refusal of an agent's id, or a backend
    /// failure.
    async fn places(&self, reader: &Reader, agents: &[String]) -> MemoryResult<Vec<PlaceSummary>>;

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

    /// Delete every entry of `place` the reader may delete, each as [`forget`](Self::forget) does,
    /// and say how many went. What a member may not delete in a project stays, and is not counted.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// [`MemoryError::PlaceNotFound`] as in [`list`](Self::list), or a backend failure. What went
    /// before a failure is gone, and calling again deletes the rest.
    async fn forget_all(&self, reader: &Reader, place: &Place) -> MemoryResult<u64>;
}

/// A [`MemoryCatalog`] held behind an `Arc`.
pub type DynMemoryCatalog = Arc<dyn MemoryCatalog>;

/// Refuse a [`places`](MemoryCatalog::places) call that names too many agents, or a bad id.
pub(crate) fn check_agents(agents: &[String]) -> MemoryResult<()> {
    if agents.len() > MAX_AGENTS {
        return Err(MemoryError::TooManyAgents {
            agents: agents.len(),
            limit: MAX_AGENTS,
        });
    }
    agents
        .iter()
        .try_for_each(|agent| Place::Agent(agent.clone()).validate())
}

/// The page of `entries` that `query` asks for: the filters, the order and the cursor, which are
/// the same whatever stores the entries. `devices` is the caller's.
pub(crate) fn page_of(
    mut entries: Vec<CatalogEntry>,
    query: &CatalogQuery,
) -> MemoryResult<CatalogPage> {
    let after = query.cursor.as_deref().map(parse_cursor).transpose()?;
    let needle = query.search.as_deref().unwrap_or_default().to_lowercase();
    entries.retain(|entry| {
        query.tier.is_none_or(|tier| entry.tier == tier)
            && holds(entry, &needle)
            && query
                .conversation
                .as_ref()
                .is_none_or(|wanted| entry.sources.iter().any(|s| &s.conversation == wanted))
            && after.is_none_or(|(at, id)| position(entry) > (Reverse(at), id))
    });
    entries.sort_by(|a, b| position(a).cmp(&position(b)));
    let more = entries.len() > query.page_size();
    entries.truncate(query.page_size());
    let next = entries.last().filter(|_| more).map(cursor);
    Ok(CatalogPage {
        entries,
        devices: Vec::new(),
        next,
    })
}

/// Where an entry stands in the list: the last changed first, then by id.
fn position(entry: &CatalogEntry) -> (Reverse<i64>, &str) {
    (Reverse(entry.updated.0.as_microsecond()), &entry.id)
}

fn holds(entry: &CatalogEntry, needle: &str) -> bool {
    [&entry.root_cause, &entry.remedy, &entry.rationale]
        .iter()
        .any(|text| text.to_lowercase().contains(needle))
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
    fn a_limit_is_a_whole_number_also_when_the_wire_has_only_doubles() {
        let limit = |limit: serde_json::Value| {
            serde_json::from_value::<CatalogQuery>(json!({ "limit": limit })).map(|q| q.limit)
        };
        assert_eq!(limit(json!(50)).unwrap(), Some(50));
        assert_eq!(limit(json!(50.0)).unwrap(), Some(50));
        assert_eq!(limit(json!(null)).unwrap(), None);
        for wrong in [json!(1.5), json!(-1), json!(-1.0), json!("50"), json!(1e30)] {
            assert!(limit(wrong).is_err());
        }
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
