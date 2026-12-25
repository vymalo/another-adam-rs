//! The `adam-memory-testkit` evidence suite against MongoDB (feature `memory`).
//!
//! ```sh
//! ADAM_TEST_MONGODB_URI=mongodb://localhost:27017 cargo test -p adam-store-mongodb --features memory
//! ```
//!
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Every test
//! process gets its own **collection**, shared by the two scopes of the two-scope case and thrown
//! away with the process, so a second run starts empty.
#![cfg(feature = "memory")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::OnceCell;
use std::sync::Arc;

use adam_memory::{DynEvidence, MemoryScope};
use adam_memory_testkit::EvidencePlan;
use adam_store_mongodb::evidence::MongoEvidence;

fn collection() -> &'static str {
    static NAME: OnceCell<String> = OnceCell::const_new();
    adam_cell::get_or_init(&NAME, || {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after 1970")
            .as_nanos();
        format!("adam_evidence_test_{nanos}")
    })
}

fn available() -> bool {
    adam_core::testing::test_env("ADAM_TEST_MONGODB_URI").is_some()
}

async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")
        .expect("the suite checked the variable");
    let database = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let client = mongodb::Client::with_uri_str(&uri)
        .await
        .expect("a MongoDB client");
    Arc::new(
        MongoEvidence::new(
            &client.database(&database),
            collection(),
            plan.settings.clone(),
            scope.clone(),
        )
        .expect("a collection"),
    )
}

adam_memory_testkit::evidence_conformance!(crate::make, crate::available);

/// What is opened for one person from the deployment's store is that person's.
#[tokio::test]
async fn scopes_opened_from_one_store_are_apart() {
    let Some(uri) = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI") else {
        return;
    };
    let database = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let client = mongodb::Client::with_uri_str(&uri)
        .await
        .expect("a MongoDB client");
    let store = MongoEvidence::new(
        &client.database(&database),
        collection(),
        EvidencePlan::default().settings,
        MemoryScope::new("opener"),
    )
    .expect("a collection");
    adam_memory_testkit::scopes_cases::evidence_opened_from_one_store_is_apart(
        std::sync::Arc::new(store),
    )
    .await;
}
