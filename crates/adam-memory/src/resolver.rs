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
    pub project: Option<String>,
}

impl RunSubject {
    /// A run of `caller`, with no verified person and no project.
    #[must_use]
    pub fn new(caller: impl Into<String>) -> Self {
        Self {
            caller: caller.into(),
            person: None,
            project: None,
        }
    }

    /// The person the host verified.
    #[must_use]
    pub fn person(mut self, person: Reader) -> Self {
        self.person = Some(person);
        self
    }

    /// The project the host verified.
    #[must_use]
    pub fn project(mut self, project: impl Into<String>) -> Self {
        self.project = Some(project.into());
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
    /// the run goes on without a memory. A backend failure for a resolver that asks elsewhere.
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
        let place = match &subject.project {
            Some(project) => Place::Project(project.clone()),
            None => Place::Agent(self.agent.clone()),
        };
        place.validate()?;
        let l1 = Scope::of(person, &place);
        let l2 = l1.memory_scope().ok_or(MemoryError::NoPerson)?;
        Ok(RunScope {
            audience: l1.audience(),
            l1,
            l2,
        })
    }
}
