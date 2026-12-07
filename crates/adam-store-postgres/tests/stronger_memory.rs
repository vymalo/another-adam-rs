//! ADR 0095, T6: the L2 `Memory` adapter (`PgMemory`) against the reference model and under 32 writers. Every handle has a
//! pool of **four** connections, two handles race on one database, and a round has 32 workers.
//!
//! Skipped when `ADAM_TEST_POSTGRES_URL` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Every case names its
//! scopes and audiences afresh, so the rows of a run never meet another's.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::{DynMemory, MemoryScope};
use adam_memory_testkit::LessonPlan;
use adam_postgres::PgConfig;
use adam_store_postgres::PgMemory;

/// The suite's table prefix: the one table of `tests/memory.rs`, created idempotently under the migration lock.
const TABLE_PREFIX: &str = "adam_mem_test_";

fn available() -> bool {
    test_env("ADAM_TEST_POSTGRES_URL").is_some()
}

fn handle(plan: &LessonPlan, scope: &MemoryScope) -> PgMemory {
    let url = test_env("ADAM_TEST_POSTGRES_URL").expect("the suite checked the variable");
    let pool = PgConfig::parse(&url)
        .expect("ADAM_TEST_POSTGRES_URL")
        .pool(4)
        .expect("a lazy pool");
    PgMemory::from_pool(pool, plan.settings.clone(), scope.clone())
        .with_table_prefix(TABLE_PREFIX)
        .expect("prefix")
}

async fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    let memory = handle(plan, scope);
    memory.migrate().await.expect("the memory DDL");
    Arc::new(memory)
}

adam_memory_testkit::memory_properties!(crate::make, crate::available);

mod races {
    adam_memory_testkit::memory_races!(super::make, super::available);
}
