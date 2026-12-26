//! The scope of one run: whose memory it reads and writes, in L1 and in L2 (ADR 0107, slice M3).
//!
//! The host reads the run's [`RunSubject`] from what it verified and asks the deployment's
//! [`ScopeResolver`]. [`ConfiguredScope`] is the default, for a deployment that verifies no person;
//! [`PersonScope`] keeps every person apart, and gives a run with no verified person no memory.

use std::sync::Arc;

use async_trait::async_trait;

use crate::{Audience, MemoryError, MemoryResult, MemoryScope, Place, Reader, Scope};

/// What the host knows of a run. Every field but `caller` is a fact the host verified; none is
/// ever read from what the model or the message says.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunSubject {
    /// The caller: the bearer index of the request, which is a server and not a person.
    pub caller: String,
    /// The person of the statement the host verified.
    pub person: Option<Reader>,
    /// The project the run works in, once the host has checked that the person is a member.
    pub project: Option<RunProject>,
    /// What the run may do with the person's own memory; `None` when it has none. Not read in a project.
    pub memory: Option<Access>,
}

/// The project a run works in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunProject {
    /// The project's id.
    pub id: String,
    /// What the run may do with the project's memory; `None` when it has none, because the project
    /// or its chat keeps none.
    pub memory: Option<Access>,
}

/// What a run may do with the memory it works in. A closed set on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    /// It recalls and records.
    Write,
    /// It recalls. Nothing of this run is kept: not everybody who reads the memory may read it.
    Read,
}

impl RunSubject {
    /// A run of `caller`, with no verified person and no project. Once it has a person, it may record.
    #[must_use]
    pub fn new(caller: impl Into<String>) -> Self {
        Self {
            caller: caller.into(),
            person: None,
            project: None,
            memory: Some(Access::Write),
        }
    }

    /// The person the host verified.
    #[must_use]
    pub fn person(mut self, person: Reader) -> Self {
        self.person = Some(person);
        self
    }

    /// What the host verified that the run may do with the person's own memory; `None` for nothing.
    #[must_use]
    pub fn memory(mut self, memory: Option<Access>) -> Self {
        self.memory = memory;
        self
    }

    /// The project the host verified, and what the run may do with its memory.
    #[must_use]
    pub fn project(mut self, id: impl Into<String>, memory: Option<Access>) -> Self {
        let id = id.into();
        self.project = Some(RunProject { id, memory });
        self
    }
}

/// Where one run's memory is, in both tiers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunScope {
    /// The L1 scope.
    pub l1: Scope,
    /// The L2 scope.
    pub l2: MemoryScope,
    /// Who the run is, inside the L2 scope.
    pub audience: Audience,
    /// Whether the run may record.
    pub access: Access,
    /// The agent, where several people and agents share the scope: an attempt then says whose run
    /// made it. `None` where the scope itself says it.
    pub shared_as: Option<String>,
}

/// Says where a run's memory is.
///
/// Two people never get one answer, except in a project both are in. An answer depends on the
/// subject alone, so a replayed step finds what the first one wrote.
#[async_trait]
pub trait ScopeResolver: Send + Sync + 'static {
    /// The scope of the run `subject`.
    ///
    /// # Errors
    ///
    /// [`MemoryError::NoPerson`] when the resolver needs a verified person and the run has none:
    /// the run goes on without a memory. [`MemoryError::NoMemoryHere`] when its chat or its project keeps none
    /// for it: the person's own is never used instead. A backend failure for a resolver that asks elsewhere.
    async fn resolve(&self, subject: &RunSubject) -> MemoryResult<RunScope>;
}

/// A [`ScopeResolver`] held behind an `Arc`.
pub type DynScopeResolver = Arc<dyn ScopeResolver>;

/// The default: L1 by caller, and the one L2 scope the deployment configured.
///
/// It keeps callers apart in L1, and nobody apart in L2. A server that calls for many people is
/// one caller, so a deployment behind one uses [`PersonScope`].
#[derive(Clone, Debug)]
pub struct ConfiguredScope {
    deployment: String,
    agent: String,
    l2: MemoryScope,
}

impl ConfiguredScope {
    /// The scope of `agent` in `deployment`, with the L2 scope `l2`.
    #[must_use]
    pub fn new(deployment: impl Into<String>, agent: impl Into<String>, l2: MemoryScope) -> Self {
        Self {
            deployment: deployment.into(),
            agent: agent.into(),
            l2,
        }
    }
}

#[async_trait]
impl ScopeResolver for ConfiguredScope {
    async fn resolve(&self, subject: &RunSubject) -> MemoryResult<RunScope> {
        let l1 = Scope::agent(&self.deployment, &subject.caller, &self.agent);
        l1.validate()?;
        Ok(RunScope {
            audience: l1.audience(),
            l1,
            l2: self.l2.clone(),
            access: Access::Write,
            shared_as: None,
        })
    }
}

/// Each verified person's own memory with one agent, or the project's in a project.
///
/// It never reads the caller. A run with no verified person has no memory, in a project too.
#[derive(Clone, Debug)]
pub struct PersonScope {
    agent: String,
}

impl PersonScope {
    /// The scopes of `agent`.
    #[must_use]
    pub fn new(agent: impl Into<String>) -> Self {
        Self {
            agent: agent.into(),
        }
    }
}

#[async_trait]
impl ScopeResolver for PersonScope {
    async fn resolve(&self, subject: &RunSubject) -> MemoryResult<RunScope> {
        let person = subject
            .person
            .as_ref()
            .filter(|person| person.validate().is_ok())
            .ok_or(MemoryError::NoPerson)?;
        let (place, access, shared_as) = match &subject.project {
            Some(project) => (
                Place::Project(project.id.clone()),
                project.memory.ok_or(MemoryError::NoMemoryHere)?,
                Some(self.agent.clone()),
            ),
            None => (
                Place::Agent(self.agent.clone()),
                subject.memory.ok_or(MemoryError::NoMemoryHere)?,
                None,
            ),
        };
        place.validate()?;
        let l1 = Scope::of(person, &place);
        let l2 = l1.memory_scope().ok_or(MemoryError::NoPerson)?;
        Ok(RunScope {
            audience: l1.audience(),
            l1,
            l2,
            access,
            shared_as,
        })
    }
}
