//! The L1 key: whose memory it is ([`Holder`]) and its [`Kind`]. No L1 entry crosses a holder.

use serde::{Deserialize, Serialize};

use crate::{Audience, MemoryError, MemoryResult, MemoryScope, Place, Reader};

/// The kind of an L1 scope: the agent itself, or one repository it works in.
///
/// A closed set on purpose: a new kind must fail to compile in every host and adapter.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The agent's own memory, served whatever repository a run prepared.
    Agent,
    /// One repository's memory, served only to a run that prepared it.
    Repository(Repository),
}

impl Kind {
    fn key(&self) -> String {
        match self {
            Self::Agent => "agent".to_owned(),
            Self::Repository(repository) => repository.key(),
        }
    }
}

/// A repository an L1 scope is keyed by: `repository:<host>/<owner>/<name>`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Repository {
    /// The host, such as `github.com`.
    pub host: String,
    /// The owner or organisation.
    pub owner: String,
    /// The repository's name.
    pub name: String,
}

impl Repository {
    /// A repository.
    #[must_use]
    pub fn new(host: impl Into<String>, owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// The key `Kind::Repository` stores under: `repository:<host>/<owner>/<name>`.
    ///
    /// This is also the **audience** a repository-scoped lesson is served to inside an L2 store:
    /// the promotion pass (ADR 0081 M7/M8) writes it and a run that prepared the repository is
    /// served it, from this one function. Format it here, never by hand: a second spelling of the
    /// key would split one repository's lessons in two.
    #[must_use]
    pub fn key(&self) -> String {
        format!("repository:{}/{}/{}", self.host, self.owner, self.name)
    }
}

/// Whose memory a scope is.
///
/// A closed set on purpose: a new holder must fail to compile in every host and adapter.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Holder {
    /// The process that calls: the bearer index of the request (ADR 0072), for a deployment that
    /// verifies no person. It is **not** a person: a server that calls for many people is one caller.
    Caller {
        /// The deployment.
        deployment: String,
        /// The caller.
        caller: String,
        /// The agent.
        agent: String,
    },
    /// A verified person, for all their agents ([`Place::Person`]).
    Person {
        /// The person's subject.
        person: String,
    },
    /// One agent with one verified person ([`Place::Agent`]).
    Agent {
        /// The person's subject.
        person: String,
        /// The agent.
        agent: String,
    },
    /// A project, whoever of its members the run is for ([`Place::Project`]).
    Project {
        /// The project's id.
        project: String,
    },
}

impl Holder {
    /// Every component with its name, for the checks that read them all.
    fn components(&self) -> Vec<(&'static str, &str)> {
        match self {
            Self::Caller {
                deployment,
                caller,
                agent,
            } => vec![
                ("deployment", deployment),
                ("caller", caller),
                ("agent", agent),
            ],
            Self::Person { person } => vec![("person", person)],
            Self::Agent { person, agent } => vec![("person", person), ("agent", agent)],
            Self::Project { project } => vec![("project", project)],
        }
    }

    /// The text a verified holder is stored under, in L1 and in L2: a JSON list, so no component
    /// can forge another's boundary and no two holders share a text. `None` for a caller, whose
    /// scopes the deployment configures.
    fn stored(&self) -> Option<String> {
        let parts: Vec<&str> = match self {
            Self::Caller { .. } => return None,
            Self::Person { person } => vec!["person", person],
            Self::Agent { person, agent } => vec!["agent", person, agent],
            Self::Project { project } => vec!["project", project],
        };
        Some(serde_json::Value::from(parts).to_string())
    }
}

/// What an L1 entry is keyed by: whose memory it is, and the agent itself or one repository.
///
/// [`Scope::of`] is the scope of one [`Place`] of a verified person, and the only one that keeps
/// people apart. [`Scope::agent`] and [`Scope::repository`] key by the caller instead: for a
/// deployment that verifies no person. The key does not name a worker or a device, so two workers
/// that mount one folder share one L1, and the same place has the same scope on every device.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "StoredScope", into = "StoredScope")]
pub struct Scope {
    holder: Holder,
    kind: Kind,
}

/// A [`Scope`] as it is written. A caller's keeps the flat form it had before people were told
/// apart, so a folder written then is still read, under the same names.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum StoredScope {
    Caller {
        deployment: String,
        caller: String,
        agent: String,
        kind: Kind,
    },
    Held {
        holder: Holder,
        kind: Kind,
    },
}

impl From<StoredScope> for Scope {
    fn from(stored: StoredScope) -> Self {
        match stored {
            StoredScope::Caller {
                deployment,
                caller,
                agent,
                kind,
            } => Self {
                holder: Holder::Caller {
                    deployment,
                    caller,
                    agent,
                },
                kind,
            },
            StoredScope::Held { holder, kind } => Self { holder, kind },
        }
    }
}

impl From<Scope> for StoredScope {
    fn from(scope: Scope) -> Self {
        match scope.holder {
            Holder::Caller {
                deployment,
                caller,
                agent,
            } => Self::Caller {
                deployment,
                caller,
                agent,
                kind: scope.kind,
            },
            holder => Self::Held {
                holder,
                kind: scope.kind,
            },
        }
    }
}

impl Scope {
    /// The scope of `place` for the verified person `reader`.
    ///
    /// A project's scope does not name the person: every member's runs share it. Whoever builds
    /// one has checked that the person is a member.
    #[must_use]
    pub fn of(reader: &Reader, place: &Place) -> Self {
        let person = reader.as_str().to_owned();
        let holder = match place {
            Place::Person => Holder::Person { person },
            Place::Agent(agent) => Holder::Agent {
                person,
                agent: agent.clone(),
            },
            Place::Project(project) => Holder::Project {
                project: project.clone(),
            },
        };
        Self {
            holder,
            kind: Kind::Agent,
        }
    }

    /// The same holder's memory of one repository.
    #[must_use]
    pub fn in_repository(mut self, repository: Repository) -> Self {
        self.kind = Kind::Repository(repository);
        self
    }

    /// The same scope with another caller. A verified holder has none and stays as it is.
    #[must_use]
    pub fn with_caller(mut self, name: impl Into<String>) -> Self {
        if let Holder::Caller { caller, .. } = &mut self.holder {
            *caller = name.into();
        }
        self
    }

    /// An agent-scoped key of a caller.
    #[must_use]
    pub fn agent(
        deployment: impl Into<String>,
        caller: impl Into<String>,
        agent: impl Into<String>,
    ) -> Self {
        Self {
            holder: Holder::Caller {
                deployment: deployment.into(),
                caller: caller.into(),
                agent: agent.into(),
            },
            kind: Kind::Agent,
        }
    }

    /// A repository-scoped key of a caller.
    #[must_use]
    pub fn repository(
        deployment: impl Into<String>,
        caller: impl Into<String>,
        agent: impl Into<String>,
        repository: Repository,
    ) -> Self {
        Self::agent(deployment, caller, agent).in_repository(repository)
    }

    /// Whose memory it is.
    #[must_use]
    pub fn holder(&self) -> &Holder {
        &self.holder
    }

    /// The kind.
    #[must_use]
    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    /// The L2 scope of the same holder. `None` for a caller: the deployment configures that one.
    #[must_use]
    pub fn memory_scope(&self) -> Option<MemoryScope> {
        self.holder.stored().map(MemoryScope::new)
    }

    /// Who the holder's lessons are served to, inside [`memory_scope`](Self::memory_scope): the
    /// agent of an agent's place, and [`Audience::ANY_AGENT`] in a place several agents share.
    #[must_use]
    pub fn audience(&self) -> Audience {
        match &self.holder {
            Holder::Caller { agent, .. } | Holder::Agent { agent, .. } => Audience::new(agent),
            Holder::Person { .. } | Holder::Project { .. } => Audience::new(Audience::ANY_AGENT),
        }
    }

    /// The canonical key an adapter stores under. Components are separated by a unit separator, or
    /// are one JSON list, so no component can forge another's boundary.
    pub(crate) fn key(&self) -> String {
        let holder = self.holder.stored().unwrap_or_else(|| {
            let parts: Vec<&str> = self
                .holder
                .components()
                .into_iter()
                .map(|(_, value)| value)
                .collect();
            parts.join("\u{1f}")
        });
        format!("{holder}\u{1f}{}", self.kind.key())
    }

    /// A human-readable stem for a file or directory name, before its hash. It never names a
    /// person.
    pub(crate) fn slug(&self) -> String {
        let text = match (&self.kind, &self.holder) {
            (Kind::Repository(repository), _) => format!(
                "{}-{}-{}",
                repository.host, repository.owner, repository.name
            ),
            (Kind::Agent, Holder::Caller { agent, .. } | Holder::Agent { agent, .. }) => {
                agent.clone()
            }
            (Kind::Agent, Holder::Person { .. }) => "person".to_owned(),
            (Kind::Agent, Holder::Project { .. }) => "project".to_owned(),
        };
        crate::slug::slug(&text, 40)
    }

    pub(crate) fn validate(&self) -> MemoryResult<()> {
        for (field, value) in self.holder.components() {
            if value.trim().is_empty() {
                return Err(MemoryError::EmptyScope { field });
            }
        }
        if let Kind::Repository(repository) = &self.kind {
            for (field, value) in [
                ("repository host", &repository.host),
                ("repository owner", &repository.owner),
                ("repository name", &repository.name),
            ] {
                if value.trim().is_empty() {
                    return Err(MemoryError::EmptyScope { field });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;

    fn places() -> Vec<Scope> {
        let (ada, ben) = (Reader::new("ada"), Reader::new("ben"));
        let project = Place::Project("p-1".to_owned());
        vec![
            Scope::of(&ada, &Place::Person),
            Scope::of(&ben, &Place::Person),
            Scope::of(&ada, &Place::Agent("writer".to_owned())),
            Scope::of(&ben, &Place::Agent("writer".to_owned())),
            Scope::of(&ada, &Place::Agent("coder".to_owned())),
            Scope::of(&ada, &project),
            Scope::of(&ada, &project).in_repository(Repository::new("h", "o", "n")),
            // Values that try to be another holder's.
            Scope::of(&Reader::new("ada\",\"writer"), &Place::Person),
            Scope::of(&Reader::new("ada\u{1f}writer"), &Place::Person),
            Scope::agent("agent", "ada", "writer"),
            Scope::agent("[\"agent\"", "\"ada\"", "\"writer\"]"),
        ]
    }

    #[test]
    fn no_two_holders_share_a_key_in_either_memory() {
        let scopes = places();
        let keys: BTreeSet<String> = scopes.iter().map(Scope::key).collect();
        assert_eq!(keys.len(), scopes.len());
        let held: Vec<MemoryScope> = scopes
            .iter()
            .filter(|scope| scope.kind == Kind::Agent)
            .filter_map(Scope::memory_scope)
            .collect();
        assert_eq!(held.len(), 8);
        assert_eq!(held.iter().collect::<BTreeSet<_>>().len(), held.len());
    }

    #[test]
    fn the_members_of_a_project_share_its_memory() {
        let place = Place::Project("p-1".to_owned());
        let of = |person| Scope::of(&Reader::new(person), &place);
        assert_eq!(of("ada"), of("ben"));
        assert_eq!(of("ada").audience().as_str(), Audience::ANY_AGENT);
    }

    #[test]
    fn a_scope_survives_being_written_and_a_callers_keeps_its_first_form() {
        for scope in places() {
            let text = serde_json::to_string(&scope).unwrap();
            assert_eq!(serde_json::from_str::<Scope>(&text).unwrap(), scope);
        }
        let flat = json!({"deployment": "d", "caller": "c", "agent": "a", "kind": "agent"});
        let scope = Scope::agent("d", "c", "a");
        assert_eq!(serde_json::to_value(&scope).unwrap(), flat);
        assert_eq!(scope.key(), "d\u{1f}c\u{1f}a\u{1f}agent");
        assert_eq!(scope.memory_scope(), None);
    }

    #[test]
    fn a_file_name_never_names_the_person_and_an_empty_one_is_refused() {
        for scope in places()
            .iter()
            .filter(|scope| scope.memory_scope().is_some())
        {
            assert!(!scope.slug().contains("ada"), "{}", scope.slug());
        }
        let nobody = Scope::of(&Reader::new(" "), &Place::Agent("writer".to_owned()));
        assert!(matches!(
            nobody.validate(),
            Err(MemoryError::EmptyScope { field: "person" })
        ));
    }
}
