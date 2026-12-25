//! The catalog a person sees (`adam_memory::StoreCatalog`) over Redis' lessons and evidence: the
//! suite of the port, and a forget that leaves no part of a lesson.
//!
//! ```sh
//! ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379 cargo test -p adam-memory-redis --test catalog
//! ```
//!
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Each case
//! opens its scopes under a name of its own, so a second run starts empty.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::testing::test_env;
use adam_memory::InProcessSiMemory;
use adam_memory_redis::{RedisEvidence, RedisMemory};
use adam_memory_testkit::{EvidencePlan, LessonPlan, Plan, StoreHarness, memory_scope};

const PREFIX: &str = "adam-catalog-test";

fn available() -> bool {
    test_env("ADAM_TEST_REDIS_URL").is_some()
}

async fn make() -> StoreHarness {
    let url = test_env("ADAM_TEST_REDIS_URL").expect("the suite checked the variable");
    let lessons = RedisMemory::open(&url, LessonPlan::default().settings, memory_scope("-"));
    let evidence = RedisEvidence::open(&url, EvidencePlan::default().settings, memory_scope("-"));
    let l1 = InProcessSiMemory::new(Plan::default().settings);
    StoreHarness::new(
        Arc::new(l1),
        lessons.unwrap().with_key_prefix(PREFIX),
        evidence.unwrap().with_key_prefix(PREFIX),
    )
}

adam_memory_testkit::store_catalog_conformance!(crate::make, crate::available);
