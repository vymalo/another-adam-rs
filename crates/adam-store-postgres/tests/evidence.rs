//! [`adam_memory_testkit::evidence_conformance!`] against the PostgreSQL evidence adapter
//! (feature `memory`): the suite the in-process reference passes, on a real database.
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
//!   cargo nextest run -p adam-store-postgres --features memory
//! ```
//!
//! The URL is read through `test_env`: with `ADAM_TEST_REQUIRE_DB=1` a missing URL is a failure, and
//! without the flag every test returns (the macro's second argument is the hook). The table is the
//! suite's own, created idempotently once per process, and the scope the kit hands `make` gains a
//! per-process suffix, so two processes never read each other's rows and a re-run is clean.
//! `TRUNCATE adam_ev_test_memory_evidence` clears a development database.
#![cfg(feature = "memory")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::OnceCell;
use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::{DynEvidence, MemoryScope};
use adam_memory_testkit::EvidencePlan;
use adam_postgres::PgConfig;
use adam_store_postgres::PgEvidence;
use deadpool_postgres::Pool;

/// One identity per test process: the tail of every scope name.
fn identity() -> &'static str {
    static ID: OnceCell<String> = OnceCell::const_new();
    adam_cell::get_or_init(&ID, || {
        format!(
            "{}_{}",
            std::process::id(),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        )
    })
}

const TABLE_PREFIX: &str = "adam_ev_test_";

fn available() -> bool {
    test_env("ADAM_TEST_POSTGRES_URL").is_some()
}

fn url() -> String {
    test_env("ADAM_TEST_POSTGRES_URL").expect("ADAM_TEST_POSTGRES_URL: the suite needs a server")
}

/// A small pool per adapter: a connection's driver task lives on the runtime that opened it, and
/// every test is its own runtime.
fn pool() -> Pool {
    PgConfig::parse(&url())
        .expect("ADAM_TEST_POSTGRES_URL")
        .pool(2)
        .expect("a lazy pool")
}

/// Create the table and the function once per process, through the adapter's own door.
async fn migrate_once() {
    static DONE: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    DONE.get_or_init(|| async {
        let plan = EvidencePlan::default();
        PgEvidence::from_pool(pool(), plan.settings.clone(), MemoryScope::new("migrate"))
            .with_table_prefix(TABLE_PREFIX)
            .expect("prefix")
            .migrate()
            .await
            .expect("the evidence DDL, once per process");
    })
    .await;
}

/// The scope the kit hands `make`, with this process's suffix; an **empty** scope stays empty (the
/// kit's `an_empty_configured_scope_is_refused` exists to see the adapter refuse it).
fn scoped(scope: &MemoryScope) -> MemoryScope {
    if scope.as_str().is_empty() {
        return scope.clone();
    }
    MemoryScope::new(format!("{}-{}", scope.as_str(), identity()))
}

async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    migrate_once().await;
    Arc::new(
        PgEvidence::from_pool(pool(), plan.settings.clone(), scoped(scope))
            .with_table_prefix(TABLE_PREFIX)
            .expect("prefix"),
    )
}

adam_memory_testkit::evidence_conformance!(crate::make, crate::available);

/// `migrate` is idempotent: a second call, and one from another adapter of the same prefix, change
/// nothing and fail nothing.
#[tokio::test]
async fn migrate_is_idempotent() {
    if !available() {
        return;
    }
    migrate_once().await;
    let plan = EvidencePlan::default();
    let evidence = PgEvidence::from_pool(
        pool(),
        plan.settings.clone(),
        scoped(&MemoryScope::new("idem")),
    )
    .with_table_prefix(TABLE_PREFIX)
    .expect("prefix");
    evidence.migrate().await.expect("a second migrate");
    evidence.migrate().await.expect("a third migrate");
}

/// A person's evidence opened from the deployment's store is that person's.
#[tokio::test]
async fn scopes_opened_from_one_store_are_apart() {
    if !available() {
        return;
    }
    migrate_once().await;
    let evidence = PgEvidence::from_pool(
        pool(),
        EvidencePlan::default().settings,
        scoped(&MemoryScope::new("opener")),
    )
    .with_table_prefix(TABLE_PREFIX)
    .expect("prefix");
    adam_memory_testkit::scopes_cases::evidence_opened_from_one_store_is_apart(Arc::new(evidence))
        .await;
}
