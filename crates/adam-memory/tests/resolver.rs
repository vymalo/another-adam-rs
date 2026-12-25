//! The scope of a run: `PersonScope` passes the suite, and the default, which knows callers only,
//! is what the suite must reject.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_memory::{
    ConfiguredScope, DynScopeResolver, MemoryScope, PersonScope, Reader, RunSubject, Scope,
};
use adam_memory_testkit::person_scope_cases;

fn person(agent: &str) -> DynScopeResolver {
    Arc::new(PersonScope::new(agent))
}

fn configured(agent: &str) -> DynScopeResolver {
    Arc::new(ConfiguredScope::new(
        "deployment",
        agent,
        MemoryScope::new("release-1"),
    ))
}

adam_memory_testkit::person_scope_conformance!(crate::person);

#[tokio::test]
#[should_panic(expected = "one L1 scope for two memories")]
async fn a_resolver_that_takes_the_server_for_the_person_is_rejected() {
    person_scope_cases::two_people_behind_one_caller_are_apart(configured).await;
}

/// The default is what a deployment had before: L1 by caller, one configured L2 scope.
#[tokio::test]
async fn the_default_keeps_callers_apart_and_the_configured_l2() {
    let resolver = configured("coder");
    let run = RunSubject::new("1").person(Reader::new("ada"));
    let scope = resolver.resolve(&run).await.unwrap();
    assert_eq!(scope.l1, Scope::agent("deployment", "1", "coder"));
    assert_eq!(scope.l2, MemoryScope::new("release-1"));
    assert_eq!(scope.audience.as_str(), "coder");
    assert!(resolver.resolve(&RunSubject::new("")).await.is_err());
}
