//! The catalog a person sees (`adam_memory::StoreCatalog`) over PostgreSQL's lessons and evidence
//! (feature `memory`): the suite of the port, and a forget that leaves no part of a lesson.
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
//!   cargo nextest run -p adam-store-postgres --features memory --test catalog
//! ```
//!
//! The tables are the suite's own, created once per process. Each case opens its scopes under a name
//! of its own, so a re-run is clean. `TRUNCATE adam_cat_test_memory_lesson,
//! adam_cat_test_memory_evidence, adam_cat_test_memory_evidence_tombstone` clears a database.
#![cfg(feature = "memory")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::InProcessSiMemory;
use adam_memory_testkit::{EvidencePlan, LessonPlan, Plan, StoreHarness, memory_scope};
use adam_postgres::PgConfig;
use adam_store_postgres::{PgEvidence, PgMemory};
use tokio::sync::OnceCell;

const TABLE_PREFIX: &str = "adam_cat_test_";

fn available() -> bool {
    test_env("ADAM_TEST_POSTGRES_URL").is_some()
}

async fn make() -> StoreHarness {
    static MIGRATED: OnceCell<()> = OnceCell::const_new();
    let url = test_env("ADAM_TEST_POSTGRES_URL").expect("the suite needs a server");
    let pool = PgConfig::parse(&url).unwrap().pool(2).expect("a lazy pool");
    let lessons = PgMemory::from_pool(
        pool.clone(),
        LessonPlan::default().settings,
        memory_scope("-"),
    )
    .with_table_prefix(TABLE_PREFIX)
    .unwrap();
    let evidence = PgEvidence::from_pool(pool, EvidencePlan::default().settings, memory_scope("-"))
        .with_table_prefix(TABLE_PREFIX)
        .unwrap();
    MIGRATED
        .get_or_init(|| async {
            lessons.migrate().await.expect("the lessons' DDL");
            evidence.migrate().await.expect("the evidence's DDL");
        })
        .await;
    let l1 = InProcessSiMemory::new(Plan::default().settings);
    StoreHarness::new(Arc::new(l1), lessons, evidence)
}

adam_memory_testkit::store_catalog_conformance!(crate::make, crate::available);
