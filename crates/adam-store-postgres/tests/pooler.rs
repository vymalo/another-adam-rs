//! The store behind a PgBouncer in transaction mode (ADR 0092): the shared conformance suites on a
//! pool that reaches the database only through the pooler, with the migration on the direct URL and
//! a statement timeout set.
//!
//! Needs `ADAM_TEST_POSTGRES_URL` (the server itself) and `ADAM_TEST_POOLER_URL` (PgBouncer 1.21 or
//! later, `pool_mode = transaction`, `max_prepared_statements` above 0, in front of the same server).
//! Skipped without them; `ADAM_TEST_REQUIRE_DB=1` (CI sets it) fails instead of skipping.
//! `tools/check-pooler.sh` starts the pooler and runs this target.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::DynStore;
use adam_postgres::{PgConfig, PoolSettings};
use adam_store_postgres::PgStore;

/// A store whose pool is the pooler's URL, and whose `direct` is the server's. The prefix is its
/// own, so this binary and `conformance` can run side by side on one database.
async fn make_store() -> Option<DynStore> {
    let direct = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    let pooled = adam_core::testing::test_env("ADAM_TEST_POOLER_URL")?;
    assert_ne!(direct, pooled, "the pooler URL must not be the server's");
    let settings = PoolSettings {
        max_connections: 8,
        // Set as `SET LOCAL` in each transaction, so the pooler keeps it.
        statement_timeout_ms: 30_000,
        ..PoolSettings::default()
    };
    let store = PgStore::from_settings(
        PgConfig::parse(&pooled).expect("pooler URL"),
        Some(PgConfig::parse(&direct).expect("direct URL")),
        &settings,
    )
    .expect("pool")
    .with_table_prefix("adam_pooled_")
    .expect("prefix");
    Some(Arc::new(store))
}

adam_store_testkit::store_conformance!(make_store);

adam_store_testkit::blob_conformance!(make_store);

adam_store_testkit::body_conformance!(make_store);

adam_store_testkit::activity_conformance!(make_store);
adam_store_testkit::activity_epoch_conformance!(make_store, false);

/// Migrating twice and pinging through the pooler: the session lock rides the direct connection and
/// leaves nothing behind, so a second migration and later statements do not block.
#[tokio::test]
async fn migrate_twice_through_the_pooler() {
    let Some(store) = make_store().await else {
        return;
    };
    store.migrate().await.expect("first migrate");
    store.migrate().await.expect("second migrate");
}
