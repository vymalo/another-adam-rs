//! ADR 0095, T6: the L2 `Memory` adapter (`RedisMemory`) against the reference model and under 32 writers. Two adapters
//! (two connections) race on one server, with 32 workers.
//!
//! Skipped when `ADAM_TEST_REDIS_URL` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails). Every case names its
//! scopes and audiences afresh; every process has its own key prefix.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use adam_cell::OnceCell;
use adam_memory::{DynMemory, MemoryScope};
use adam_memory_testkit::LessonPlan;

fn prefix() -> &'static str {
    static PREFIX: OnceCell<String> = OnceCell::const_new();
    adam_cell::get_or_init(&PREFIX, || {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        format!("adam-memory-redis-stronger:{}:{nanos}", std::process::id())
    })
}

fn available() -> bool {
    adam_core::testing::test_env("ADAM_TEST_REDIS_URL").is_some()
}

async fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    let url = adam_core::testing::test_env("ADAM_TEST_REDIS_URL")
        .expect("the suite checked the variable");
    Arc::new(
        adam_memory_redis::RedisMemory::open(url, plan.settings.clone(), scope.clone())
            .expect("the URL parses")
            .with_key_prefix(prefix()),
    )
}

adam_memory_testkit::memory_properties!(crate::make, crate::available);

mod races {
    adam_memory_testkit::memory_races!(super::make, super::available);
}
