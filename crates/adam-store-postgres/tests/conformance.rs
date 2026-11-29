//! Runs the shared conformance suite against a real PostgreSQL.
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres@localhost:5432/adam_test cargo test -p adam-store-postgres
//! ```
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_postgres::PgStore;

async fn make_store() -> Option<adam_core::DynStore> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    // Each #[tokio::test] has its own runtime, so each gets its own small pool.
    let config = adam_postgres::PgConfig::parse(&url).expect("DATABASE_URL");
    let pool = config.pool(8).expect("pool");
    let prefix = std::env::var("ADAM_TEST_TABLE_PREFIX").unwrap_or_else(|_| "adam_test_".into());
    Some(Arc::new(
        PgStore::from_pool(pool)
            .with_table_prefix(&prefix)
            .expect("prefix"),
    ))
}

adam_store_testkit::store_conformance!(make_store);

adam_store_testkit::blob_conformance!(make_store);

adam_store_testkit::body_conformance!(make_store);

adam_store_testkit::transcript_measurement!(make_store);

adam_store_testkit::headless_measurement!(make_store);
adam_store_testkit::activity_conformance!(make_store);
adam_store_testkit::activity_epoch_conformance!(make_store, false);
