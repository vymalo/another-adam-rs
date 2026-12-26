//! [`adam_memory_testkit::si_memory_conformance!`] and its races against an agent's own L1 in
//! PostgreSQL (feature `memory`), and what only a shared database can prove.
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
//!   cargo nextest run -p adam-store-postgres --features stronger --test si_memory
//! ```
//!
//! Every store the suite asks for is a copy of its own, so each gets a table of its own. The tables
//! are named `t<uuid>_si_memory` and stay in the database.
#![cfg(feature = "memory")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::{DynSiMemory, Scope, Settings, SiMemory};
use adam_memory_testkit::{Plan, draft, scope};
use adam_postgres::PgConfig;
use adam_store_postgres::PgShelfRows;

fn available() -> bool {
    test_env("ADAM_TEST_POSTGRES_URL").is_some()
}

fn new_prefix() -> String {
    format!("t{}_", uuid::Uuid::new_v4().simple())
}

async fn open(prefix: &str, settings: Settings) -> DynSiMemory {
    let url = test_env("ADAM_TEST_POSTGRES_URL").expect("the suite needs a server");
    let pool = PgConfig::parse(&url).unwrap().pool(2).expect("a lazy pool");
    let rows = PgShelfRows::from_pool(pool)
        .with_table_prefix(prefix)
        .unwrap();
    rows.migrate().await.expect("the table");
    Arc::new(rows.memory(settings))
}

async fn make(plan: &Plan) -> DynSiMemory {
    open(&new_prefix(), plan.settings.clone()).await
}

adam_memory_testkit::si_memory_conformance!(crate::make, crate::available);

#[cfg(feature = "stronger")]
mod races {
    use tokio::sync::OnceCell;

    use super::*;

    /// Two handles on one table, as two replicas have.
    async fn make(plan: &Plan) -> DynSiMemory {
        static ONE: OnceCell<String> = OnceCell::const_new();
        let prefix = ONE.get_or_init(|| async { new_prefix() }).await;
        open(prefix, plan.settings.clone()).await
    }

    adam_memory_testkit::si_memory_races!(make, crate::available);
}

fn lesson(key: &str) -> adam_memory::AttemptDraft {
    draft("the lockfile is stale", key)
        .remedy("regenerate the lockfile")
        .predicted("the build resolves its dependencies")
}

async fn causes(memory: &DynSiMemory, scope: &Scope) -> Vec<String> {
    let problems = memory.recall(scope).await.unwrap();
    problems.into_iter().map(|it| it.root_cause).collect()
}

/// A pod that starts again, or a second replica: both are the same copy, so what one forgets the
/// other does not serve, and neither counts as another device.
#[tokio::test]
async fn replicas_and_restarts_are_one_copy() {
    if !available() {
        return;
    }
    let (prefix, plan, scope) = (new_prefix(), Plan::default(), scope("replicas"));
    let first = open(&prefix, plan.settings.clone()).await;
    first.record(&scope, lesson("run/tool:1")).await.unwrap();
    let second = open(&prefix, plan.settings.clone()).await;
    assert_eq!(causes(&second, &scope).await, ["the lockfile is stale"]);
    let extended = second.record(&scope, lesson("run/tool:2")).await.unwrap();
    assert_eq!(extended.attempts.len(), 2);
    let told = first.changes(&scope, None).await.unwrap();
    assert_eq!(told.changes.len(), 1, "one problem of one copy");
    assert_eq!(second.scopes().await.unwrap(), std::slice::from_ref(&scope));
    assert!(
        second
            .forget(&scope, "the lockfile is stale")
            .await
            .unwrap()
    );
    assert!(causes(&first, &scope).await.is_empty());
    assert!(first.scopes().await.unwrap().is_empty());
}
