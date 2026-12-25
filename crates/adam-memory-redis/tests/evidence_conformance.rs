//! The `adam-memory-testkit` evidence suite against a real Redis.
//!
//! ```sh
//! ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379 \
//!     cargo test -p adam-memory-redis --test evidence_conformance
//! ```
//!
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Every test
//! process gets its own key prefix, so the suite's fixed scopes never read a previous run's records.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::OnceCell;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use adam_memory::{DynEvidence, MemoryScope};
use adam_memory_testkit::EvidencePlan;

fn prefix() -> &'static str {
    static PREFIX: OnceCell<String> = OnceCell::const_new();
    adam_cell::get_or_init(&PREFIX, || {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or(0);
        format!("adam-evidence-redis:{}:{}", std::process::id(), nanos)
    })
}

fn available() -> bool {
    adam_core::testing::test_env("ADAM_TEST_REDIS_URL").is_some()
}

async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    let url = adam_core::testing::test_env("ADAM_TEST_REDIS_URL")
        .expect("the suite checked the variable");
    Arc::new(
        adam_memory_redis::RedisEvidence::open(url, plan.settings.clone(), scope.clone())
            .expect("the URL parses")
            .with_key_prefix(prefix()),
    )
}

adam_memory_testkit::evidence_conformance!(crate::make, crate::available);

/// A person's evidence opened from the deployment's store is that person's.
#[tokio::test]
async fn scopes_opened_from_one_store_are_apart() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_REDIS_URL") else {
        return;
    };
    let settings = EvidencePlan::default().settings;
    let evidence =
        adam_memory_redis::RedisEvidence::open(url, settings, MemoryScope::new("opener"))
            .expect("the URL parses")
            .with_key_prefix(prefix());
    adam_memory_testkit::scopes_cases::evidence_opened_from_one_store_is_apart(Arc::new(evidence))
        .await;
}
