//! ADR 0095, T6: the L2 `Memory` adapter (`MongoMemory`) against the reference model and under 32 writers. Two clients
//! of four connections each race on one collection, with 32 workers.
//!
//! Skipped when `ADAM_TEST_MONGODB_URI` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Every case names its
//! scopes and audiences afresh.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::{DynMemory, MemoryScope};
use adam_memory_testkit::LessonPlan;
use adam_store_mongodb::memory::MongoMemory;
use mongodb::options::ClientOptions;

const COLLECTION: &str = "adam_memory_stronger";

fn available() -> bool {
    test_env("ADAM_TEST_MONGODB_URI").is_some()
}

async fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    let uri = test_env("ADAM_TEST_MONGODB_URI").expect("the suite checked the variable");
    let database = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let mut options = ClientOptions::parse(&uri).await.expect("a MongoDB URI");
    options.max_pool_size = Some(4);
    let client = mongodb::Client::with_options(options).expect("a MongoDB client");
    Arc::new(
        MongoMemory::new(
            &client.database(&database),
            COLLECTION,
            plan.settings.clone(),
            scope.clone(),
        )
        .expect("a collection"),
    )
}

adam_memory_testkit::memory_properties!(crate::make, crate::available);

mod races {
    adam_memory_testkit::memory_races!(super::make, super::available);
}
