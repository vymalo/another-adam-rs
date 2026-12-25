//! The catalog a person sees (`adam_memory::StoreCatalog`) over MongoDB's lessons and evidence
//! (feature `memory`): the suite of the port, and a forget that leaves no part of a lesson.
//!
//! ```sh
//! ADAM_TEST_MONGODB_URI=mongodb://localhost:27017 \
//!   cargo test -p adam-store-mongodb --features memory --test catalog
//! ```
//!
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Each case
//! opens its scopes under a name of its own, so a second run starts empty.
#![cfg(feature = "memory")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::InProcessSiMemory;
use adam_memory_testkit::{EvidencePlan, LessonPlan, Plan, StoreHarness, memory_scope};
use adam_store_mongodb::evidence::MongoEvidence;
use adam_store_mongodb::memory::MongoMemory;

fn available() -> bool {
    test_env("ADAM_TEST_MONGODB_URI").is_some()
}

async fn make() -> StoreHarness {
    let uri = test_env("ADAM_TEST_MONGODB_URI").expect("the suite checked the variable");
    let name = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let client = mongodb::Client::with_uri_str(&uri)
        .await
        .expect("a MongoDB client");
    let database = client.database(&name);
    let lessons = MongoMemory::new(
        &database,
        "adam_catalog_test_lessons",
        LessonPlan::default().settings,
        memory_scope("-"),
    );
    let evidence = MongoEvidence::new(
        &database,
        "adam_catalog_test_evidence",
        EvidencePlan::default().settings,
        memory_scope("-"),
    );
    let l1 = InProcessSiMemory::new(Plan::default().settings);
    StoreHarness::new(Arc::new(l1), lessons.unwrap(), evidence.unwrap())
}

adam_memory_testkit::store_catalog_conformance!(crate::make, crate::available);
