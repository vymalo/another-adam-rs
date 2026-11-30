//! ADR 0095, T3a (the fault sweep and clock skew): the PostgreSQL store against the reference model, with a fault at every call and skewed clocks.
//! Skipped when `ADAM_TEST_POSTGRES_URL` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails).
//! `ADAM_TEST_TABLE_PREFIX` names the tables, as in `conformance.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_postgres::PgStore;

async fn make_store() -> Option<adam_core::DynStore> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    let config = adam_postgres::PgConfig::parse(&url).expect("DATABASE_URL");
    let pool = config.pool(8).expect("pool");
    let prefix = std::env::var("ADAM_TEST_TABLE_PREFIX").unwrap_or_else(|_| "adam_test_".into());
    let store = PgStore::from_pool(pool)
        .with_table_prefix(&prefix)
        .expect("prefix");
    Some(Arc::new(store))
}

adam_store_testkit::store_faults!(make_store);
