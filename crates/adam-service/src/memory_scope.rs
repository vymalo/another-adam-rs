//! [`memory_scopes_of`]: whose memory a deployment's runs work in (ADR 0107 slice M3).

use std::sync::Arc;

use adam_memory::{ConfiguredScope, DynScopeResolver, MemoryScope, PersonScope};

/// The scopes of `agent`'s runs.
///
/// `per_person` is [`PersonSettings::is_on`](crate::PersonSettings::is_on). Where the deployment
/// verifies people (`PERSON_MODE` is not `off`) each has a memory of their own
/// with the agent, and a run with no verified person has none. Otherwise the memory is what it was
/// before: L1 by calling server, and one L2 scope named after the agent. There is no variable for
/// it: a deployment that serves several people verifies them.
#[must_use]
pub fn memory_scopes_of(per_person: bool, agent: &str) -> DynScopeResolver {
    if per_person {
        tracing::info!("the memory is kept apart for each verified person");
        Arc::new(PersonScope::new(agent))
    } else {
        tracing::info!(
            "the memory is kept by calling server, not by person: PERSON_MODE is off, so do not serve several people through one server with it"
        );
        Arc::new(ConfiguredScope::new(agent, agent, MemoryScope::new(agent)))
    }
}

#[cfg(test)]
mod tests {
    use adam_memory::{Reader, RunSubject};

    use super::*;

    #[tokio::test]
    async fn people_are_apart_as_soon_as_they_are_verified() {
        let run = |person: &str| RunSubject::new("1").person(Reader::new(person));
        let scopes = memory_scopes_of(true, "coder");
        let ada = scopes.resolve(&run("ada")).await.expect("a person");
        let ben = scopes.resolve(&run("ben")).await.expect("a person");
        assert_ne!(ada.l1, ben.l1);
        assert_ne!(ada.l2, ben.l2);
        assert!(scopes.resolve(&RunSubject::new("1")).await.is_err());

        let off = memory_scopes_of(false, "coder");
        let one = off.resolve(&RunSubject::new("1")).await.expect("a caller");
        assert_eq!(one.l2, MemoryScope::new("coder"));
    }
}
