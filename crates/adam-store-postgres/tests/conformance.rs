//! Runs the shared conformance suite against a real PostgreSQL.
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres@localhost:5432/adam_test cargo test -p adam-store-postgres
//! ```
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails).
//!
//! With `ADAM_STORE_WRITE_PATH=queue` (and `--features pgmq`, pgmq installed in the database) the
//! same suites run through the pgmq write path: the commit and the journal append are queue
//! messages applied by a consumer (ADR 0094 decision 3, slice Q1). Without the feature the store
//! refuses `queue`, so the run fails instead of passing on the direct path.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_postgres::{PgStore, WritePath};

async fn make_store() -> Option<adam_core::DynStore> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    // Each #[tokio::test] has its own runtime, so each gets its own small pool.
    let config = adam_postgres::PgConfig::parse(&url).expect("DATABASE_URL");
    let pool = config.pool(8).expect("pool");
    let prefix = std::env::var("ADAM_TEST_TABLE_PREFIX").unwrap_or_else(|_| "adam_test_".into());
    let mut store = PgStore::from_pool(pool)
        .with_table_prefix(&prefix)
        .expect("prefix");
    if let Ok(setting) = std::env::var("ADAM_STORE_WRITE_PATH") {
        let path = WritePath::parse(&setting).expect("ADAM_STORE_WRITE_PATH is direct or queue");
        store = store.with_write_path(path).expect("the write path");
    }
    Some(Arc::new(store))
}

adam_store_testkit::store_conformance!(make_store);

adam_store_testkit::blob_conformance!(make_store);

adam_store_testkit::body_conformance!(make_store);

adam_store_testkit::transcript_measurement!(make_store);

adam_store_testkit::headless_measurement!(make_store);
adam_store_testkit::activity_conformance!(make_store);
adam_store_testkit::activity_epoch_conformance!(make_store, false);
