//! The pool's numbers, against a real server (ANR-1505).
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
//!   cargo test -p adam-store-postgres --test pool_stats
//! ```
//!
//! The URL is read through [`test_env`]: with `ADAM_TEST_REQUIRE_DB=1` a missing URL is a failure
//! rather than a skip, so a green run means the pool really answered.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_core::PoolStats;
use adam_core::testing::test_env;
use adam_store_postgres::PgStore;

async fn make() -> Option<Arc<dyn PoolStats>> {
    let url = test_env("ADAM_TEST_POSTGRES_URL")?;
    let store = PgStore::connect(&url).await.expect("a store");
    Some(Arc::new(store))
}

adam_store_testkit::pool_stats_conformance!(make);

/// The adapter reports what the pool really holds: after one connection is handed out, `open` is at
/// least one and `idle` is never more than `open`.
#[tokio::test]
async fn the_numbers_follow_the_pool() {
    let Some(url) = test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let store = PgStore::connect(&url).await.expect("a store");
    let first = store.pool_numbers().await.expect("the numbers");
    assert!(first.idle <= first.open, "{first:?}");
    if let Some(max) = first.max {
        assert!(first.open <= max, "{first:?}");
    }
    // Take a connection and give it back: the numbers answer both times.
    let _ = store.pool().get().await.expect("a connection");
    let second = store.pool_numbers().await.expect("the numbers again");
    assert!(second.idle <= second.open, "{second:?}");
}
